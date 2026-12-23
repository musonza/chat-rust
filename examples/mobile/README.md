# musonza-chat for phones

A small Flutter app for Android and iOS that follows [Use it from a mobile app](../../docs/src/getting-started/mobile-apps.md), with the [demo](../demo) as its server: sign-in with a token, an inbox with unread counts and who is online, live messages, typing, read receipts, photos, retries that never send twice, and catching up after the app was away.

![The inbox and a conversation](screenshot.png)

## Run it

Start the [demo](../demo#run-it), listening on every address so a phone can reach it. In `examples/demo`, with `APP_URL` in `.env` set to `http://<your computer's address>:8000` (photos load from it):

```shell
cargo run -- reverb:start
cargo run -- serve --host 0.0.0.0
cargo run -- queue:work
```

Then, with Flutter 3.50 or newer, in this folder:

```shell
flutter run \
    --dart-define=API_URL=http://192.168.1.20:8000/api/mobile \
    --dart-define=REVERB_HOST=192.168.1.20
```

An Android emulator reaches your computer at `10.0.2.2`, and an iOS simulator at `localhost`, the default. Sign in as `alice@example.com` with the password `password`, and open the demo in a browser as Bob.

For a server on the internet, add `--dart-define=REVERB_PORT=443`, `REVERB_TLS=true` and `REVERB_APP_KEY=...`.

## Push notifications

They are off until you set up a [Firebase](https://console.firebase.google.com) project:

1. Add an Android app (`dev.example.chat_mobile`) and an iOS app (`dev.example.chatMobile`) to the project, or change those ids to your own first.
2. For iOS, add the Push Notifications capability to `ios/Runner.xcworkspace` in Xcode, and upload your APNs key under Cloud Messaging in the console.
3. Give the demo the project's id and a service account key (`FIREBASE_PROJECT` and `FIREBASE_CREDENTIALS` in its `.env`), and `CHAT_NOTIFY_AFTER_MINUTES=0` to send at once.
4. Run the app with `FIREBASE_PROJECT`, `FIREBASE_SENDER_ID`, `FIREBASE_APP_ID` and `FIREBASE_API_KEY` as further `--dart-define`s, from the app's settings in the console. The app id and key differ between Android and iOS.

## Where things are

| File | What it does |
| --- | --- |
| `lib/api.dart` | The HTTP routes, with the token and `X-Socket-ID` |
| `lib/live.dart` | The WebSocket: subscribing on every connection, and noticing a dead one |
| `lib/chat.dart` | The inbox and the open conversation: events, catching up, sending and retrying |
| `lib/session.dart` | Keeping the token, and going to and from the background |
| `lib/push.dart` | Firebase: registering the phone, and opening a conversation from a tap |

## Test it

`integration_test/app_test.dart` signs in as Alice in the real app while Bob writes over HTTP. It needs a running, seeded demo, and any device:

```shell
flutter test integration_test
```

On Linux the app also needs `libsecret` and an unlocked keyring to store the token. The app was tested this way, on a Linux desktop. It has not run on a phone yet, and its push notifications have not been tried with a real Firebase project.
