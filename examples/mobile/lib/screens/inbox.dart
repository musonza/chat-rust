import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../chat.dart';
import '../models.dart';
import '../push.dart';
import 'conversation.dart';

class InboxScreen extends StatefulWidget {
  const InboxScreen({super.key, required this.chat, required this.onSignOut});

  final Chat chat;
  final Future<void> Function() onSignOut;

  @override
  State<InboxScreen> createState() => _InboxScreenState();
}

class _InboxScreenState extends State<InboxScreen> {
  Chat get chat => widget.chat;

  @override
  void initState() {
    super.initState();
    Push.tapped.addListener(_openTapped);
    chat.addListener(_openTapped); // The tap may come before the inbox.
  }

  @override
  void dispose() {
    Push.tapped.removeListener(_openTapped);
    chat.removeListener(_openTapped);
    super.dispose();
  }

  void _openTapped() {
    final id = Push.tapped.value;
    final entry = chat.inbox?.where((entry) => entry.id == id).firstOrNull;
    if (entry == null) return;
    Push.tapped.value = null;
    if (chat.open?.id == id) return;
    Navigator.popUntil(context, (route) => route.isFirst);
    unawaited(_open(entry));
  }

  Future<void> _open(InboxEntry entry) async {
    final conversation = chat.openConversation(entry);
    await Navigator.push(
      context,
      MaterialPageRoute<void>(
        builder: (_) =>
            ConversationScreen(chat: chat, conversation: conversation),
      ),
    );
    chat.closeConversation(conversation);
  }

  bool _online(InboxEntry entry) => entry.people.any(
    (person) => person.key != chat.me && chat.online.contains(person.key),
  );

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(
      title: const Text('Chats'),
      actions: [
        IconButton(
          tooltip: 'Sign out',
          icon: const Icon(Icons.logout),
          onPressed: widget.onSignOut,
        ),
      ],
    ),
    body: ListenableBuilder(
      listenable: chat,
      builder: (context, _) {
        final inbox = chat.inbox;
        if (inbox == null) {
          return const Center(child: CircularProgressIndicator());
        }
        return RefreshIndicator(
          onRefresh: chat.catchUp,
          child: ListView(
            children: [
              for (final entry in inbox)
                ListTile(
                  leading: Badge(
                    isLabelVisible: _online(entry),
                    backgroundColor: Colors.green,
                    child: CircleAvatar(child: Text(entry.title[0])),
                  ),
                  title: Text(entry.title),
                  trailing: entry.unread == 0
                      ? null
                      : Badge(
                          label: Text(
                            entry.unread >= 100 ? '99+' : '${entry.unread}',
                          ),
                        ),
                  onTap: () => _open(entry),
                ),
            ],
          ),
        );
      },
    ),
  );
}
