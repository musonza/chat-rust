import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'config.dart';
import 'models.dart';

class ApiException implements Exception {
  ApiException(this.status, this.message);

  final int status;
  final String message;

  @override
  String toString() => message;
}

/// The server's routes, called with this phone's token.
class Api {
  Api({http.Client? client}) : _http = client ?? http.Client();

  final http.Client _http;

  String? token;

  /// Leaves this phone out of the broadcasts of its own changes.
  String? socketId;

  /// Called when the server no longer accepts the token.
  void Function()? onSignedOut;

  Map<String, String> get headers => {
    // Without this, errors come back as redirects and pages.
    'Accept': 'application/json',
    if (token != null) 'Authorization': 'Bearer $token',
    'X-Socket-ID': ?socketId,
  };

  Future<dynamic> get(String path) => _send(_request('GET', path));

  Future<dynamic> send(String method, String path, [Json? body]) {
    final request = _request(method, path);
    if (body != null) {
      request.headers['Content-Type'] = 'application/json';
      request.body = jsonEncode(body);
    }
    return _send(request);
  }

  Future<Message> sendMessage(int conversation, Outgoing message) async {
    final path = '/chat/conversations/$conversation/messages';
    final data = {'client_id': message.clientId};
    final photo = message.photo;
    if (photo == null) {
      return Message.fromJson(
        await send('POST', path, {'body': message.body, 'data': data}) as Json,
      );
    }

    final request =
        http.MultipartRequest('POST', Uri.parse('${Config.apiUrl}$path'))
          ..headers.addAll(headers)
          ..fields['body'] = message.body
          // A form has no nested JSON, so each key is a field of its own.
          ..fields['data[client_id]'] = message.clientId
          ..files.add(await http.MultipartFile.fromPath('files[]', photo));
    return Message.fromJson(
      await _send(request, timeout: const Duration(minutes: 2)) as Json,
    );
  }

  http.Request _request(String method, String path) =>
      http.Request(method, Uri.parse('${Config.apiUrl}$path'))
        ..headers.addAll(headers);

  Future<dynamic> _send(
    http.BaseRequest request, {
    Duration timeout = const Duration(seconds: 15),
  }) async {
    final response = await http.Response.fromStream(await _http.send(request))
        .timeout(timeout);
    // `response.body` would guess Latin-1 when no charset is given.
    final text = utf8.decode(response.bodyBytes);
    if (response.statusCode < 300) {
      return text.isEmpty ? null : jsonDecode(text);
    }
    // Not for a late answer to someone who has signed out since.
    if (response.statusCode == 401 &&
        token != null &&
        request.headers['Authorization'] == 'Bearer $token') {
      onSignedOut?.call();
    }

    String message = 'Something went wrong (${response.statusCode}).';
    try {
      message = (jsonDecode(text) as Json)['message'] as String;
    } on Object {
      // Not one of the server's own errors, such as a proxy's error page.
    }
    throw ApiException(response.statusCode, message);
  }
}
