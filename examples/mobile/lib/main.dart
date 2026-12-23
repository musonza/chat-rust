import 'package:material_ui/material_ui.dart';

import 'screens/inbox.dart';
import 'screens/sign_in.dart';
import 'session.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(ChatApp(session: Session()..restore()));
}

class ChatApp extends StatelessWidget {
  const ChatApp({super.key, required this.session});

  final Session session;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'Chat',
    debugShowCheckedModeBanner: false,
    theme: ThemeData(colorScheme: .fromSeed(seedColor: Colors.indigo)),
    home: ListenableBuilder(
      listenable: session,
      builder: (context, _) {
        final chat = session.chat;
        if (!session.ready) return const Scaffold();
        if (chat == null) return SignInScreen(session: session);
        // A new key per sign-in, so nothing carries over to the next person.
        return InboxScreen(
          key: ObjectKey(chat),
          chat: chat,
          onSignOut: session.signOut,
        );
      },
    ),
  );
}
