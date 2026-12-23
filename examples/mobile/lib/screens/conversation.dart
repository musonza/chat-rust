import 'dart:io';

import 'package:image_picker/image_picker.dart';
import 'package:material_ui/material_ui.dart';

import '../chat.dart';
import '../models.dart';

class ConversationScreen extends StatefulWidget {
  const ConversationScreen({
    super.key,
    required this.chat,
    required this.conversation,
  });

  final Chat chat;
  final OpenConversation conversation;

  @override
  State<ConversationScreen> createState() => _ConversationScreenState();
}

class _ConversationScreenState extends State<ConversationScreen> {
  final _text = TextEditingController();

  OpenConversation get conversation => widget.conversation;

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _send() {
    final body = _text.text.trim();
    if (body.isEmpty) return;
    _text.clear();
    conversation.send(body);
  }

  Future<void> _sendPhoto() async {
    // Resizing also turns an iPhone's HEIC photos into JPEG.
    final photo = await ImagePicker().pickImage(
      source: ImageSource.gallery,
      maxWidth: 2048,
      maxHeight: 2048,
      imageQuality: 85,
    );
    if (photo != null) await conversation.send('', photo: photo.path);
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(conversation.title)),
    body: SafeArea(
      child: ListenableBuilder(
        listenable: widget.chat,
        builder: (context, _) => Column(
          children: [
            Expanded(child: _messages()),
            if (conversation.typing.isNotEmpty)
              Padding(
                padding: const EdgeInsets.all(8),
                child: Text('${conversation.typing.join(', ')} is typing…'),
              ),
            Padding(
              padding: const EdgeInsets.all(8),
              child: Row(
                children: [
                  IconButton(
                    tooltip: 'Send a photo',
                    icon: const Icon(Icons.photo_outlined),
                    onPressed: _sendPhoto,
                  ),
                  Expanded(
                    child: TextField(
                      key: const Key('composer'),
                      controller: _text,
                      onChanged: (_) => conversation.typed(),
                      textInputAction: TextInputAction.send,
                      // Unlike `onSubmitted`, keeps the keyboard open.
                      onEditingComplete: _send,
                      decoration: const InputDecoration(hintText: 'Message'),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Send',
                    icon: const Icon(Icons.send),
                    onPressed: _send,
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    ),
  );

  Widget _messages() {
    if (!conversation.loaded) {
      return const Center(child: CircularProgressIndicator());
    }
    final outgoing = conversation.outgoing.reversed.toList();
    final messages = conversation.messages;
    return NotificationListener<ScrollEndNotification>(
      onNotification: (scroll) {
        if (scroll.metrics.extentAfter < 200) conversation.loadOlder();
        return false;
      },
      child: ListView.builder(
        reverse: true,
        padding: const EdgeInsets.all(12),
        itemCount: outgoing.length + messages.length,
        itemBuilder: (context, index) => index < outgoing.length
            ? _outgoing(outgoing[index])
            : _message(messages[index - outgoing.length]),
      ),
    );
  }

  Widget _outgoing(Outgoing message) => GestureDetector(
    onTap: message.failed ? () => conversation.retry(message) : null,
    child: _Bubble(
      mine: true,
      note: message.failed ? 'Not sent. Tap to try again.' : 'Sending…',
      children: [
        if (message.photo != null) Image.file(File(message.photo!), width: 220),
        if (message.body.isNotEmpty) Text(message.body),
      ],
    ),
  );

  Widget _message(Message message) {
    final mine = message.sender == widget.chat.me;
    final sender = conversation.people[message.sender]?.name ?? 'Someone';
    final notes = [
      if (!mine) sender,
      if (message.edited && !message.unsent) 'Edited',
      if (mine && !message.unsent && conversation.seen(message)) 'Seen',
    ];
    return _Bubble(
      mine: mine,
      note: notes.join(' · '),
      children: [
        for (final file in message.attachments)
          if (file.isImage && file.url != null)
            // Cached by the file's id, since each load signs a new link.
            Image.network(file.url!, key: ValueKey(file.id), width: 220)
          else
            Text('📎 ${file.name}'),
        if (message.unsent)
          const Text('Message unsent', style: TextStyle(fontStyle: .italic))
        else if (message.body.isNotEmpty)
          Text(message.body),
      ],
    );
  }
}

class _Bubble extends StatelessWidget {
  const _Bubble({
    required this.mine,
    required this.note,
    required this.children,
  });

  final bool mine;
  final String note;
  final List<Widget> children;

  @override
  Widget build(BuildContext context) {
    final colors = Theme.of(context).colorScheme;
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: Column(
        crossAxisAlignment: mine ? .end : .start,
        children: [
          Container(
            constraints: const BoxConstraints(maxWidth: 300),
            margin: const EdgeInsets.only(top: 8),
            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
            decoration: BoxDecoration(
              color: mine
                  ? colors.primaryContainer
                  : colors.surfaceContainerHighest,
              borderRadius: BorderRadius.circular(16),
            ),
            child: Column(crossAxisAlignment: .start, children: children),
          ),
          if (note.isNotEmpty)
            Text(note, style: Theme.of(context).textTheme.labelSmall),
        ],
      ),
    );
  }
}
