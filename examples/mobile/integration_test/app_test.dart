import 'dart:convert';
import 'dart:io';

import 'package:chat_mobile/api.dart';
import 'package:chat_mobile/config.dart';
import 'package:chat_mobile/main.dart';
import 'package:chat_mobile/models.dart';
import 'package:chat_mobile/session.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:integration_test/integration_test.dart';
import 'package:material_ui/material_ui.dart';

/// Signs in as Alice in the real app, against a running demo server, while
/// Bob writes over plain HTTP. See the README for how to run it.
void main() {
  final binding = IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  final network = _FlakyNetwork();
  late Bob bob;
  late Session session;

  setUpAll(() async => bob = await Bob.signIn());

  Future<void> pumpUntil(
    WidgetTester tester,
    bool Function() done, {
    String? reason,
    int seconds = 10,
  }) async {
    final end = DateTime.now().add(Duration(seconds: seconds));
    while (!done()) {
      if (DateTime.now().isAfter(end)) {
        final shown = find
            .byType(Text)
            .evaluate()
            .map((element) => (element.widget as Text).data);
        fail('Timed out waiting for $reason. On screen: ${shown.take(20)}');
      }
      await tester.pump(const Duration(milliseconds: 50));
    }
  }

  Future<void> see(WidgetTester tester, String text, {int seconds = 10}) =>
      pumpUntil(
        tester,
        () => find.textContaining(text).evaluate().isNotEmpty,
        reason: text,
        seconds: seconds,
      );

  Future<void> type(WidgetTester tester, String field, String text) async {
    await tester.enterText(find.byKey(Key(field)), text);
    await tester.pump();
    final input = tester.widget<TextField>(find.byKey(Key(field)));
    expect(input.controller!.text, text);
  }

  Future<void> background(WidgetTester tester) async {
    for (final state in [
      AppLifecycleState.inactive,
      AppLifecycleState.hidden,
      AppLifecycleState.paused,
    ]) {
      binding.handleAppLifecycleStateChanged(state);
    }
    await tester.pump(const Duration(seconds: 1));
  }

  Future<void> foreground(WidgetTester tester) async {
    for (final state in [
      AppLifecycleState.hidden,
      AppLifecycleState.inactive,
      AppLifecycleState.resumed,
    ]) {
      binding.handleAppLifecycleStateChanged(state);
    }
    await tester.pump();
  }

  Future<void> connected(WidgetTester tester) => pumpUntil(
    tester,
    () => session.api.socketId != null,
    reason: 'the socket',
    seconds: 15,
  );

  testWidgets('a conversation between two people', (tester) async {
    // Without this, the desktop's own text input swallows some of the typing.
    tester.testTextInput.register();
    session = Session(api: Api(client: network));
    await tester.pumpWidget(ChatApp(session: session));
    await session.restore();
    if (session.chat != null) await session.signOut();
    await tester.pump();

    // A wrong password shows the server's message.
    await type(tester, 'email', 'alice@example.com');
    await type(tester, 'password', 'wrong');
    await tester.tap(find.widgetWithText(FilledButton, 'Sign in'));
    await see(tester, 'do not match our records');

    await type(tester, 'password', 'password');
    await tester.tap(find.widgetWithText(FilledButton, 'Sign in'));
    await see(tester, 'Launch team');
    await connected(tester);
    await tester.pump(const Duration(seconds: 1));

    // An unread badge appears while the inbox is open.
    final run = DateTime.now().millisecondsSinceEpoch.toRadixString(36);
    await bob.send('unread $run');
    await pumpUntil(
      tester,
      () =>
          find
              .descendant(
                of: find.widgetWithText(ListTile, 'Bob Ncube'),
                matching: find.byType(Badge),
              )
              .evaluate()
              .length ==
          2,
      reason: 'the unread badge',
    );

    // Live messages, typing and read receipts in the open conversation.
    await tester.tap(find.text('Bob Ncube'));
    await see(tester, 'unread $run');
    await tester.pumpAndSettle();
    await bob.post('typing', {'typing': true});
    await see(tester, 'Bob Ncube is typing');
    await bob.send('live $run');
    await see(tester, 'live $run');
    expect(find.textContaining('is typing'), findsNothing);

    await type(tester, 'composer', 'reply $run');
    await tester.tap(find.byTooltip('Send'));
    await see(tester, 'reply $run');
    final count = find.text('Seen').evaluate().length;
    await bob.post('read');
    await pumpUntil(
      tester,
      () => find.text('Seen').evaluate().length > count,
      reason: 'the read receipt',
    );

    // Edits, unsends, and a message too long for a broadcast.
    final edited = await bob.send('first $run');
    await see(tester, 'first $run');
    await bob.patch(edited, 'second $run');
    await see(tester, 'second $run');
    await bob.post('messages/$edited/unsend');
    await see(tester, 'Message unsent');
    await bob.send('${'long ' * 3000}end $run');
    await see(tester, 'end $run');

    // In the background the socket closes. Coming back shows what was missed,
    // here more than one page of it.
    await background(tester);
    expect(session.api.socketId, isNull);
    for (var i = 0; i < 120; i++) {
      await bob.send('away $i $run');
    }
    await foreground(tester);
    await see(tester, 'away 119 $run');
    final bodies = [
      for (final message in session.chat!.open!.messages) message.body,
    ];
    expect([
      for (var i = 0; i < 120; i++)
        if (!bodies.contains('away $i $run')) i,
    ], isEmpty);
    await connected(tester);
    await tester.pump(const Duration(seconds: 1));
    await bob.send('back $run');
    await see(tester, 'back $run');

    // The message was saved but its answer got lost: a retry sends no copy.
    network.loseNextAnswer = true;
    await type(tester, 'composer', 'once $run');
    await tester.tap(find.byTooltip('Send'));
    await see(tester, 'Not sent');
    await tester.tap(find.textContaining('once $run'));
    await pumpUntil(
      tester,
      () => session.chat!.open!.outgoing.isEmpty,
      reason: 'the retry',
    );
    expect(await bob.count('once $run'), 1);

    // It never left the phone: the retry sends it.
    network.offline = true;
    await type(tester, 'composer', 'later $run');
    await tester.tap(find.byTooltip('Send'));
    await see(tester, 'Not sent');
    network.offline = false;
    await tester.tap(find.textContaining('later $run'));
    await pumpUntil(
      tester,
      () => session.chat!.open!.outgoing.isEmpty,
      reason: 'the second retry',
    );
    expect(await bob.count('later $run'), 1);

    // Photos both ways, with links that load.
    final photo = File('${Directory.systemTemp.path}/chat-$run.png')
      ..writeAsBytesSync(base64Decode(_pixel));
    await session.chat!.open!.send('', photo: photo.path);
    await bob.sendPhoto(photo.path);
    await pumpUntil(
      tester,
      () =>
          find
              .byWidgetPredicate(
                (widget) => widget is RawImage && widget.image != null,
              )
              .evaluate()
              .length >=
          2,
      reason: 'both photos',
    );

    // Signing out ends the token.
    final token = session.api.token!;
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Sign out'));
    await see(tester, 'Password');
    final answer = await http.get(
      Uri.parse('${Config.apiUrl}/chat/conversations'),
      headers: {'Accept': 'application/json', 'Authorization': 'Bearer $token'},
    );
    expect(answer.statusCode, 401);
  });
}

const _pixel =
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';

/// The app's network, with the faults a phone sees.
class _FlakyNetwork extends http.BaseClient {
  final _inner = http.Client();
  bool offline = false;
  bool loseNextAnswer = false;

  @override
  Future<http.StreamedResponse> send(http.BaseRequest request) async {
    if (offline) throw http.ClientException('offline');
    final response = await _inner.send(request);
    if (loseNextAnswer && request.url.path.endsWith('/messages')) {
      loseNextAnswer = false;
      throw http.ClientException('the connection dropped');
    }
    return response;
  }
}

/// The other person, in their direct conversation with Alice.
class Bob {
  Bob._(this._api, this._conversation);

  final Api _api;
  final int _conversation;

  static Future<Bob> signIn() async {
    final api = Api();
    final answer = await api.send('POST', '/devices', {
      'email': 'bob@example.com',
      'password': 'password',
      'device_name': 'Bob in a test',
    }) as Json;
    api.token = answer['token'] as String;
    final inbox = await api.get('/chat/conversations') as List;
    final direct = inbox.firstWhere(
      (entry) => entry['conversation']['direct_key'] == 'user:1|user:2',
    );
    return Bob._(api, direct['conversation']['id'] as int);
  }

  String get _path => '/chat/conversations/$_conversation';

  Future<dynamic> post(String path, [Json? body]) =>
      _api.send('POST', '$_path/$path', body);

  Future<int> send(String body) async =>
      (await post('messages', {'body': body}) as Json)['id'] as int;

  Future<void> patch(int message, String body) =>
      _api.send('PATCH', '$_path/messages/$message', {'body': body});

  Future<void> sendPhoto(String path) => _api.sendMessage(
    _conversation,
    Outgoing(clientId: 'bob-photo', body: '', photo: path),
  );

  Future<int> count(String body) async {
    final page = await _api.get('$_path/messages?limit=100') as List;
    return page.where((message) => message['body'] == body).length;
  }
}
