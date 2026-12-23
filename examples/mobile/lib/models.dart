typedef Json = Map<String, dynamic>;

/// Someone in a chat, `user:42` or `bot:ada`.
class Person {
  Person({
    required this.kind,
    required this.id,
    required this.name,
    required this.lastRead,
  });

  /// From a `ParticipantView`. `details` is what the server's
  /// participant hook returns, so its fields depend on the server.
  factory Person.fromJson(Json json) => Person(
    kind: json['messageable_type'] as String,
    id: json['messageable_id'] as String,
    name: (json['details'] as Json?)?['name'] as String? ?? 'Someone',
    lastRead: json['last_read_message_id'] as int? ?? 0,
  );

  final String kind;
  final String id;
  final String name;

  /// The newest message they have read.
  int lastRead;

  String get key => '$kind:$id';
}

class Attachment {
  Attachment.fromJson(Json json)
    : id = json['id'] as int,
      name = json['name'] as String,
      isImage = json['is_image'] as bool,
      url = json['url'] as String?;

  final int id;
  final String name;
  final bool isImage;

  /// A signed link that expires. Broadcasts leave it out.
  final String? url;
}

class Message {
  Message({
    required this.id,
    required this.sender,
    required this.body,
    required this.clientId,
    this.edited = false,
    this.unsent = false,
    this.attachments = const [],
  });

  factory Message.fromJson(Json json, {List<dynamic>? attachments}) {
    final data = json['data'];
    return Message(
      id: json['id'] as int,
      sender: '${json['sender_type']}:${json['sender_id']}',
      body: json['body'] as String,
      clientId: data is Map ? data['client_id'] as String? : null,
      edited: json['edited_at'] != null,
      unsent: json['unsent_at'] != null,
      attachments: [
        for (final file
            in attachments ?? json['attachments'] as List? ?? const [])
          Attachment.fromJson(file as Json),
      ],
    );
  }

  final int id;
  final String sender;
  final String body;
  final String? clientId;
  final bool edited;
  final bool unsent;
  final List<Attachment> attachments;
}

/// A message on its way to the server, shown at the end of the conversation.
class Outgoing {
  Outgoing({required this.clientId, required this.body, this.photo});

  final String clientId;
  final String body;

  /// The path of a photo to send along.
  final String? photo;
  bool failed = false;
}

/// One row of the inbox.
class InboxEntry {
  InboxEntry.fromJson(Json json, String me)
    : id = (json['conversation'] as Json)['id'] as int,
      channelVersion = (json['conversation'] as Json)['channel_version'] as int,
      _name = (json['conversation'] as Json)['name'] as String?,
      _me = me,
      unread = json['unread_count'] as int,
      people = [
        for (final person in json['participants'] as List)
          Person.fromJson(person as Json),
      ];

  final int id;

  /// Part of the channel's name. It changes when someone leaves or joins.
  final int channelVersion;
  final String? _name;
  final String _me;
  final int unread;

  /// The first ten members.
  final List<Person> people;

  String get channel => 'private-chat.conversations.$id.$channelVersion';

  String get title {
    if (_name != null) return _name;
    final others = people.where((person) => person.key != _me);
    return others.isEmpty
        ? 'Notes to self'
        : others.map((person) => person.name).join(', ');
  }
}
