import 'dart:async';
import 'dart:math';

import 'package:flutter/foundation.dart';

import 'api.dart';
import 'live.dart';
import 'models.dart';

/// The inbox and the open conversation of the person signed in, kept current
/// over the WebSocket and reloaded whenever that connection comes back.
class Chat extends ChangeNotifier {
  Chat(this.api, this.userId) {
    live = Live(api);
    live.onSubscribed = () => unawaited(_quietly(catchUp));
    live.onRefused = _refused;
  }

  final Api api;
  final String userId;
  late final Live live;

  List<InboxEntry>? inbox;
  OpenConversation? open;
  final Set<String> online = {};

  /// The channel each conversation is heard on, by its id.
  final Map<int, String> _channels = {};

  Timer? _heartbeat;
  Timer? _retry;
  bool _onScreen = false;
  bool _closed = false;

  String get me => 'user:$userId';

  /// The app came to the screen: connect, and catch up once subscribed.
  Future<void> resume() async {
    if (_onScreen || _closed) return;
    _onScreen = true;
    live.listen('private-chat.participants.user.$userId', _personal);
    live.connect();
    _beat();
    _heartbeat = Timer.periodic(const Duration(seconds: 25), (_) => _beat());
    // Also now, so a phone that can't reach Reverb still shows new messages.
    await _quietly(catchUp);
  }

  /// The app left the screen. The phone would soon cut the connection anyway,
  /// and push notifications take over.
  Future<void> pause() async {
    if (!_onScreen) return;
    _onScreen = false;
    _heartbeat?.cancel();
    live.disconnect();
    await _quietly(() => api.send('DELETE', '/chat/presence'));
  }

  Future<void> signOut() async {
    await pause();
    await _quietly(() => api.send('DELETE', '/devices/current'));
    close();
  }

  /// Stops everything, also when the server ended the session.
  void close() {
    if (_closed) return;
    _closed = true;
    _onScreen = false;
    _heartbeat?.cancel();
    _retry?.cancel();
    live.close();
  }

  Future<void> catchUp() async {
    await Future.wait([
      _loadInbox(),
      _loadOnline(),
      if (open != null) open!.catchUp(),
    ]);
  }

  /// Broadcasts tell only what changes, so ask who is online now.
  Future<void> _loadOnline() async {
    final people = await api.get('/chat/presence') as List;
    if (_closed) return;
    online
      ..clear()
      ..addAll([
        for (final status in people)
          if (status['online'] == true)
            '${status['participant']['kind']}:${status['participant']['id']}',
      ]);
    notifyListeners();
  }

  Future<void> _loadInbox() async {
    final entries = await api.get('/chat/conversations') as List;
    if (_closed) return;
    inbox = [
      for (final entry in entries) InboxEntry.fromJson(entry as Json, me),
    ];
    for (final entry in inbox!) {
      _listen(entry);
    }
    notifyListeners();
  }

  void _listen(InboxEntry entry) {
    final before = _channels[entry.id];
    if (before == entry.channel) return;
    if (before != null) live.leave(before);
    _channels[entry.id] = entry.channel;
    live.listen(
      entry.channel,
      (event, data) => _conversation(entry.id, event, data),
      // It moved: what was sent before this phone followed went unheard.
      onJoined: before == null ? null : () => unawaited(_quietly(catchUp)),
    );
  }

  /// A conversation may have moved to another channel while this phone was
  /// offline, and the inbox says which. Many can be refused at once.
  void _refused() {
    if (_retry?.isActive ?? false) return;
    _retry = Timer(
      const Duration(seconds: 1),
      () => unawaited(_quietly(_loadInbox)),
    );
  }

  OpenConversation openConversation(InboxEntry entry) {
    final conversation = OpenConversation(this, entry);
    open = conversation;
    unawaited(_quietly(conversation.catchUp));
    return conversation;
  }

  void closeConversation(OpenConversation conversation) {
    if (open == conversation) open = null;
    unawaited(_quietly(_loadInbox));
  }

  /// Events for this person alone: added to a conversation, or removed.
  void _personal(String event, Json data) {
    if (event == 'ParticipantsLeft') {
      final channel = _channels.remove(data['conversation_id']);
      if (channel != null) live.leave(channel);
    }
    if (event.startsWith('Participants')) unawaited(_quietly(_loadInbox));
  }

  void _conversation(int id, String event, Json data) {
    if (event == 'PresenceChanged') {
      final who = data['participant'] as Json;
      final key = '${who['kind']}:${who['id']}';
      data['online'] == true ? online.add(key) : online.remove(key);
      notifyListeners();
    }
    // The inbox names the channel to go on listening on when members change.
    if (const {
      'MessageSent',
      'ParticipantsJoined',
      'ParticipantsLeft',
    }.contains(event)) {
      unawaited(_quietly(_loadInbox));
    }
    if (open?.id == id) open!._event(event, data);
  }

  void _beat() => unawaited(_quietly(() => api.send('POST', '/chat/presence')));

  void changed() {
    if (!_closed) notifyListeners();
  }

  /// For work nobody is waiting for. The next catch-up repairs what it missed.
  Future<void> _quietly(Future<dynamic> Function() work) async {
    try {
      await work();
    } on Object catch (error) {
      debugPrint('$error');
    }
  }
}

class OpenConversation {
  OpenConversation(this._chat, InboxEntry entry)
    : id = entry.id,
      title = entry.title,
      people = {for (final person in entry.people) person.key: person};

  static const _page = 50;

  final Chat _chat;
  final int id;
  final String title;
  final Map<String, Person> people;

  /// What the server has, by id. Broadcasts can arrive out of order.
  final Map<int, Message> _saved = {};
  final List<Outgoing> outgoing = [];
  bool loaded = false;
  bool hasOlder = false;

  final Map<String, Timer> _typing = {};
  DateTime _toldTyping = DateTime(0);

  /// Newest first.
  List<Message> get messages =>
      _saved.values.toList()..sort((a, b) => b.id.compareTo(a.id));

  List<String> get typing => [
    for (final key in _typing.keys) people[key]?.name ?? 'Someone',
  ];

  int get _newest => _saved.keys.fold(0, max);
  int get _oldest => _saved.keys.reduce(min);

  /// Whether anyone else has read this far.
  bool seen(Message message) => people.values.any(
    (person) => person.key != _chat.me && person.lastRead >= message.id,
  );

  Future<void> catchUp() async {
    final had = _newest;
    var page = await _load();
    final fresh = [...page];
    // Back to a message this phone has. After a long absence that could be
    // thousands, so past a few pages start over and load older ones on scroll.
    for (
      var pages = 1;
      had > 0 && _reaches(page) && page.last.id > had;
      pages++
    ) {
      if (pages == 5) {
        _saved.clear();
        break;
      }
      page = await _load(before: page.last.id);
      fresh.addAll(page);
    }
    if (had == 0 || _saved.isEmpty) hasOlder = _reaches(page);
    _keep(fresh);
    loaded = true;
    _chat.changed();
    await _markRead();
    await _loadPeople();
  }

  /// Everyone's names, past the inbox's ten, and how far they have read.
  Future<void> _loadPeople() async {
    final path = '/chat/conversations/$id/participants?limit=500';
    for (final json in await _chat.api.get(path) as List) {
      final person = Person.fromJson(json as Json);
      people[person.key] = person;
    }
    _chat.changed();
  }

  Future<void> loadOlder() async {
    if (!hasOlder) return;
    final page = await _load(before: _oldest);
    hasOlder = _reaches(page);
    _keep(page);
    _chat.changed();
  }

  bool _reaches(List<Message> page) => page.length == _page;

  Future<List<Message>> _load({int? before, int limit = _page}) async {
    final query = 'limit=$limit${before == null ? '' : '&before=$before'}';
    final page =
        await _chat.api.get('/chat/conversations/$id/messages?$query') as List;
    return [for (final message in page) Message.fromJson(message as Json)];
  }

  /// Merges by id, and drops the outgoing copy of a message that arrived.
  void _keep(Iterable<Message> messages) {
    for (final message in messages) {
      _saved[message.id] = message;
      if (message.clientId != null) {
        outgoing.removeWhere((sent) => sent.clientId == message.clientId);
      }
    }
  }

  Future<void> send(String body, {String? photo}) async {
    final random = Random.secure();
    final message = Outgoing(
      clientId: [
        for (var i = 0; i < 16; i++)
          random.nextInt(256).toRadixString(16).padLeft(2, '0'),
      ].join(),
      body: body,
      photo: photo,
    );
    outgoing.add(message);
    _toldTyping = DateTime(0);
    await _deliver(message);
  }

  /// The first try may have been saved with only the answer lost, so look for
  /// the message before sending it again.
  Future<void> retry(Outgoing message) async {
    message.failed = false;
    _chat.changed();
    try {
      _keep(await _load());
    } on Object {
      message.failed = true;
      _chat.changed();
      return;
    }
    _chat.changed();
    if (outgoing.contains(message)) await _deliver(message);
  }

  Future<void> _deliver(Outgoing message) async {
    _chat.changed();
    try {
      _keep([await _chat.api.sendMessage(id, message)]);
    } on Object {
      message.failed = true;
    }
    _chat.changed();
  }

  /// Tells the others, at most every few seconds.
  void typed() {
    final now = DateTime.now();
    if (now.difference(_toldTyping) < const Duration(seconds: 3)) return;
    _toldTyping = now;
    final path = '/chat/conversations/$id/typing';
    unawaited(
      _chat._quietly(() => _chat.api.send('POST', path, {'typing': true})),
    );
  }

  Future<void> _markRead() async {
    if (!_chat._onScreen || _chat.open != this) return;
    await _chat.api.send('POST', '/chat/conversations/$id/read');
  }

  void _event(String event, Json data) {
    switch (event) {
      case 'MessageSent':
        final json = data['message'] as Json;
        final files = data['attachments'] as List?;
        // A cut-off text or a file without its link: fetch the whole message.
        if (data['truncated'] == true || (files?.isNotEmpty ?? false)) {
          unawaited(_chat._quietly(() => _reload(json['id'] as int)));
        }
        final sender = _key(data['sender']);
        _keep([Message.fromJson(json, attachments: files)]);
        _typing.remove(sender)?.cancel();
        // Sending also reads what came before, without a receipt of its own.
        _read(sender, json['id'] as int);
        unawaited(_chat._quietly(_markRead));
      // An edit comes without its text.
      case 'MessageEdited' when !_saved.containsKey(data['message_id']):
        break;
      case 'MessageEdited' || 'MessageUnsent' || 'MessageRemoved':
        unawaited(_chat._quietly(() => _reload(data['message_id'] as int)));
      case 'MessagesRead':
        _read(_key(data['by']), data['last_read_message_id'] as int);
      case 'ParticipantTyping':
        final key = _key(data['participant']);
        _typing.remove(key)?.cancel();
        if (data['typing'] == true) {
          _typing[key] = Timer(const Duration(seconds: 6), () {
            _typing.remove(key);
            _chat.changed();
          });
        }
    }
    _chat.changed();
  }

  void _read(String who, int message) {
    final person = people[who];
    person?.lastRead = max(person.lastRead, message);
  }

  Future<void> _reload(int message) async {
    _keep(await _load(before: message + 1, limit: 1));
    _chat.changed();
  }

  static String _key(dynamic person) => '${person['kind']}:${person['id']}';
}
