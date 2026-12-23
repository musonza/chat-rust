import 'dart:async';
import 'dart:convert';

import 'package:dart_pusher_channels/dart_pusher_channels.dart';

import 'api.dart';
import 'config.dart';
import 'models.dart';

typedef EventHandler = void Function(String event, Json data);

/// The WebSocket to Reverb, for one sign-in. Remembers which channels the app
/// wants and subscribes to them on every new connection.
class Live {
  Live(this._api) {
    _client.onConnectionEstablished.listen((_) => _connected());
    _client.lifecycleStream.listen((state) {
      if (state != PusherChannelsClientLifeCycleState.establishedConnection) {
        _api.socketId = null;
      }
    });
  }

  final Api _api;

  /// Called after each connection, once every channel is subscribed. Load
  /// what may have been missed here, not before: a message sent between
  /// loading and subscribing would never show up.
  void Function()? onSubscribed;

  /// Called when a channel is refused, or the request to join it failed. A
  /// conversation moves to another channel when someone leaves or joins it.
  void Function()? onRefused;

  final Map<String, PrivateChannel> _channels = {};

  final _client = PusherChannelsClient.websocket(
    options: const PusherChannelsOptions.fromHost(
      scheme: Config.reverbTls ? 'wss' : 'ws',
      host: Config.reverbHost,
      port: Config.reverbPort,
      key: Config.reverbKey,
    ),
    // Without `retry()` the client gives up after a failed connection.
    connectionErrorHandler: (error, trace, retry) => retry(),
    minimumReconnectDelayDuration: const Duration(seconds: 2),
    // Notice a connection that died without a word, as when a phone moves
    // from Wi-Fi to mobile data, in half a minute.
    activityDurationOverride: const Duration(seconds: 20),
    waitForPongDuration: const Duration(seconds: 10),
  );

  void connect() => unawaited(_client.connect());

  void disconnect() => unawaited(_client.disconnect());

  void close() {
    onSubscribed = null;
    onRefused = null;
    _channels.clear();
    _client.dispose();
  }

  /// Listens on a channel, now or as soon as there is a connection. When it
  /// is now, calls [onJoined] once subscribed.
  void listen(String name, EventHandler handler, {void Function()? onJoined}) {
    if (_channels.containsKey(name)) return;
    final channel = _client.privateChannel(
      name,
      authorizationDelegate:
          EndpointAuthorizableChannelTokenAuthorizationDelegate.forPrivateChannel(
            authorizationEndpoint: Uri.parse(
              '${Config.apiUrl}/broadcasting/auth',
            ),
            headers: {
              'Accept': 'application/json',
              'Authorization': 'Bearer ${_api.token}',
            },
          ),
    );
    _channels[name] = channel;
    channel.bindToAll().listen((event) {
      // Reverb sends the payload as a JSON string inside the JSON.
      final data = event.data;
      final json = data is String ? jsonDecode(data) : data;
      if (json is Json) handler(event.name, json);
    });
    // The request that authorizes a channel can fail like any other.
    channel.onSubscriptionError().listen((_) {
      if (_channels[name] == channel) onRefused?.call();
      Timer(const Duration(seconds: 5), () {
        if (_channels[name] == channel) channel.subscribe();
      });
    });
    if (_api.socketId != null) {
      unawaited(_subscribed(channel).then((_) => onJoined?.call()));
    }
  }

  void leave(String name) => _channels.remove(name)?.unsubscribe();

  Future<void> _connected() async {
    final socket = _client.socketId;
    _api.socketId = socket;
    await Future.wait([
      for (final channel in _channels.values) _subscribed(channel),
    ]);
    if (_api.socketId == socket) onSubscribed?.call();
  }

  /// Completes once Reverb has confirmed the channel, or after a few seconds.
  Future<void> _subscribed(PrivateChannel channel) {
    final confirmed = channel.whenSubscriptionSucceeded().first.then<void>(
      (_) {},
      onError: (_) {}, // Closed while waiting.
    );
    channel.subscribe();
    return confirmed.timeout(const Duration(seconds: 5), onTimeout: () {});
  }
}
