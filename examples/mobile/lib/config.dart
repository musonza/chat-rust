/// Where the server is, given at build time:
/// `flutter run --dart-define=API_URL=https://example.com/api/mobile`.
///
/// Everything here ends up in the app people download, so it may hold only
/// public values. Never put `REVERB_APP_SECRET` in it.
abstract final class Config {
  static const apiUrl = String.fromEnvironment(
    'API_URL',
    defaultValue: 'http://localhost:8000/api/mobile',
  );
  static const reverbHost = String.fromEnvironment(
    'REVERB_HOST',
    defaultValue: 'localhost',
  );
  static const reverbPort = int.fromEnvironment(
    'REVERB_PORT',
    defaultValue: 8080,
  );
  static const reverbTls = bool.fromEnvironment('REVERB_TLS');
  static const reverbKey = String.fromEnvironment(
    'REVERB_APP_KEY',
    defaultValue: 'chat-demo-key',
  );

  /// Push notifications are off until these are set, see the README.
  static const firebaseProject = String.fromEnvironment('FIREBASE_PROJECT');
  static const firebaseSenderId = String.fromEnvironment('FIREBASE_SENDER_ID');
  static const firebaseAppId = String.fromEnvironment('FIREBASE_APP_ID');
  static const firebaseApiKey = String.fromEnvironment('FIREBASE_API_KEY');
}
