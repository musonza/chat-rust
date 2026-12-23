import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'api.dart';
import 'chat.dart';
import 'models.dart';
import 'push.dart';

/// Who is signed in on this phone. The token lives in the iOS Keychain or
/// behind the Android Keystore.
class Session extends ChangeNotifier {
  Session({Api? api}) : api = api ?? Api() {
    this.api.onSignedOut = () => unawaited(_forget());
  }

  static const _storage = FlutterSecureStorage();

  final Api api;
  Chat? chat;
  bool ready = false;

  late final AppLifecycleListener _lifecycle = AppLifecycleListener(
    onShow: () => chat?.resume(),
    onHide: () => chat?.pause(),
  );

  Future<void> restore() async {
    _lifecycle; // Starts listening.
    final token = await _storage.read(key: 'token');
    final user = await _storage.read(key: 'user_id');
    if (token != null && user != null) _start(token, user);
    ready = true;
    notifyListeners();
  }

  Future<void> signIn(String email, String password) async {
    final answer = await api.send('POST', '/devices', {
      'email': email,
      'password': password,
      'device_name': 'Flutter app',
    }) as Json;
    final token = answer['token'] as String;
    final user = answer['user_id'] as String;
    await _storage.write(key: 'token', value: token);
    await _storage.write(key: 'user_id', value: user);
    _start(token, user);
    notifyListeners();
  }

  void _start(String token, String user) {
    api.token = token;
    chat = Chat(api, user);
    unawaited(chat!.resume());
    unawaited(Push.register(api));
  }

  Future<void> signOut() async {
    await chat?.signOut();
    await _forget();
  }

  Future<void> _forget() async {
    final old = chat;
    chat = null;
    api.token = null;
    old?.close();
    await _storage.delete(key: 'token');
    await _storage.delete(key: 'user_id');
    notifyListeners();
  }
}
