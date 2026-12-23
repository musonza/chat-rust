import 'dart:async';

import 'package:firebase_core/firebase_core.dart';
import 'package:firebase_messaging/firebase_messaging.dart';
import 'package:flutter/foundation.dart';

import 'api.dart';
import 'config.dart';

/// Push notifications through Firebase, once the README's settings are in
/// place. Without them the app runs with live updates only.
abstract final class Push {
  /// The conversation of a notification someone tapped.
  static final ValueNotifier<int?> tapped = ValueNotifier(null);

  static Future<void>? _started;
  static StreamSubscription<String>? _ids;

  static bool get _enabled => Config.firebaseProject.isNotEmpty;

  /// Asks for permission and tells the server where to reach this phone.
  static Future<void> register(Api api) async {
    if (!_enabled) return;
    try {
      await (_started ??= _start());
      final messaging = FirebaseMessaging.instance;
      await messaging.requestPermission();

      // Answers `register()` with this app's Firebase installation id, and
      // fires again whenever Firebase replaces it.
      await _ids?.cancel();
      _ids = messaging.onRegistered.listen((id) async {
        if (api.token == null) return;
        try {
          await api.send('PUT', '/devices/current', {'push_id': id});
        } on Object catch (error) {
          debugPrint('$error'); // Sent again when the app next starts.
        }
      });
      await messaging.register();
    } on Object catch (error) {
      debugPrint('No push notifications: $error');
    }
  }

  static Future<void> _start() async {
    await Firebase.initializeApp(
      options: const FirebaseOptions(
        projectId: Config.firebaseProject,
        messagingSenderId: Config.firebaseSenderId,
        appId: Config.firebaseAppId,
        apiKey: Config.firebaseApiKey,
      ),
    );

    void open(RemoteMessage message) =>
        tapped.value = int.tryParse('${message.data['conversation_id']}');
    FirebaseMessaging.onMessageOpenedApp.listen(open);
    // The tap that started the app.
    final first = await FirebaseMessaging.instance.getInitialMessage();
    if (first != null) open(first);
  }
}
