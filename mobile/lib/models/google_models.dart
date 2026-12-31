String _gString(dynamic value, [String fallback = '']) =>
    value is String ? value : (value?.toString() ?? fallback);

String? _gNullableString(dynamic value) => value is String ? value : null;

bool _gBool(dynamic value, [bool fallback = false]) =>
    value is bool ? value : fallback;

bool? _gNullableBool(dynamic value) => value is bool ? value : null;

int? _gNullableInt(dynamic value) {
  if (value is int) return value;
  if (value is num) return value.toInt();
  return null;
}

Map<String, dynamic> _gMap(dynamic value) =>
    value is Map<String, dynamic>
        ? value
        : (value is Map ? Map<String, dynamic>.from(value) : <String, dynamic>{});

class GoogleAccount {
  const GoogleAccount({
    this.clientId,
    required this.hasClientSecret,
    required this.connected,
    this.email,
    required this.calendar,
    required this.mail,
    this.mailModify,
    this.mailDelete,
    required this.drive,
    this.driveModify,
  });

  final String? clientId;
  final bool hasClientSecret;
  final bool connected;
  final String? email;
  final bool calendar;
  final bool mail;
  final bool? mailModify;
  final bool? mailDelete;
  final bool drive;
  final bool? driveModify;

  factory GoogleAccount.fromJson(Map<String, dynamic> json) => GoogleAccount(
    clientId: _gNullableString(json['client_id']),
    hasClientSecret: _gBool(json['has_client_secret']),
    connected: _gBool(json['connected']),
    email: _gNullableString(json['email']),
    calendar: _gBool(json['calendar']),
    mail: _gBool(json['mail']),
    mailModify: _gNullableBool(json['mail_modify']),
    mailDelete: _gNullableBool(json['mail_delete']),
    drive: _gBool(json['drive']),
    driveModify: _gNullableBool(json['drive_modify']),
  );

  Map<String, dynamic> toJson() => {
    if (clientId != null) 'client_id': clientId,
    'has_client_secret': hasClientSecret,
    'connected': connected,
    if (email != null) 'email': email,
    'calendar': calendar,
    'mail': mail,
    if (mailModify != null) 'mail_modify': mailModify,
    if (mailDelete != null) 'mail_delete': mailDelete,
    'drive': drive,
    if (driveModify != null) 'drive_modify': driveModify,
  };
}

class CalendarEvent {
  const CalendarEvent({
    required this.id,
    required this.calendar,
    required this.calendarName,
    required this.writable,
    required this.title,
    required this.allDay,
    required this.start,
    required this.end,
    this.location,
    this.description,
    this.link,
  });

  final String id;
  final String calendar;
  final String calendarName;
  final bool writable;
  final String title;
  final bool allDay;
  final String start;
  final String end;
  final String? location;
  final String? description;
  final String? link;

  factory CalendarEvent.fromJson(Map<String, dynamic> json) => CalendarEvent(
    id: _gString(json['id']),
    calendar: _gString(json['calendar']),
    calendarName: _gString(json['calendar_name']),
    writable: _gBool(json['writable']),
    title: _gString(json['title']),
    allDay: _gBool(json['all_day']),
    start: _gString(json['start']),
    end: _gString(json['end']),
    location: _gNullableString(json['location']),
    description: _gNullableString(json['description']),
    link: _gNullableString(json['link']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'calendar': calendar,
    'calendar_name': calendarName,
    'writable': writable,
    'title': title,
    'all_day': allDay,
    'start': start,
    'end': end,
    if (location != null) 'location': location,
    if (description != null) 'description': description,
    if (link != null) 'link': link,
  };
}

class MailAttachment {
  const MailAttachment({
    required this.id,
    required this.filename,
    required this.mimeType,
    this.size,
    this.contentId,
    required this.inline,
  });

  final String id;
  final String filename;
  final String mimeType;
  final int? size;
  final String? contentId;
  final bool inline;

  factory MailAttachment.fromJson(Map<String, dynamic> json) => MailAttachment(
    id: _gString(json['id']),
    filename: _gString(json['filename']),
    mimeType: _gString(json['mime_type']),
    size: _gNullableInt(json['size']),
    contentId: _gNullableString(json['content_id']),
    inline: _gBool(json['inline']),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'filename': filename,
    'mime_type': mimeType,
    if (size != null) 'size': size,
    if (contentId != null) 'content_id': contentId,
    'inline': inline,
  };
}

class MailMessage {
  const MailMessage({
    required this.id,
    required this.from,
    required this.subject,
    required this.date,
    required this.snippet,
    required this.unread,
    this.starred,
    this.inInbox,
    this.trashed,
    this.to,
    this.body,
    this.attachments = const [],
    this.htmlBody,
    this.attachmentItems = const [],
  });

  final String id;
  final String from;
  final String subject;
  final String date;
  final String snippet;
  final bool unread;
  final bool? starred;
  final bool? inInbox;
  final bool? trashed;
  final String? to;
  final String? body;
  final List<String> attachments;
  final String? htmlBody;
  final List<MailAttachment> attachmentItems;

  factory MailMessage.fromJson(Map<String, dynamic> json) => MailMessage(
    id: _gString(json['id']),
    from: _gString(json['from']),
    subject: _gString(json['subject']),
    date: _gString(json['date']),
    snippet: _gString(json['snippet']),
    unread: _gBool(json['unread']),
    starred: _gNullableBool(json['starred']),
    inInbox: _gNullableBool(json['in_inbox']),
    trashed: _gNullableBool(json['trashed']),
    to: _gNullableString(json['to']),
    body: _gNullableString(json['body']),
    attachments: (json['attachments'] as List<dynamic>? ?? const [])
        .map((e) => e.toString())
        .toList(),
    htmlBody: _gNullableString(json['html_body']),
    attachmentItems: (json['attachment_items'] as List<dynamic>? ?? const [])
        .map((e) => MailAttachment.fromJson(_gMap(e)))
        .toList(),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'from': from,
    'subject': subject,
    'date': date,
    'snippet': snippet,
    'unread': unread,
    if (starred != null) 'starred': starred,
    if (inInbox != null) 'in_inbox': inInbox,
    if (trashed != null) 'trashed': trashed,
    if (to != null) 'to': to,
    if (body != null) 'body': body,
    if (attachments.isNotEmpty) 'attachments': attachments,
    if (htmlBody != null) 'html_body': htmlBody,
    if (attachmentItems.isNotEmpty)
      'attachment_items': attachmentItems.map((e) => e.toJson()).toList(),
  };
}

class DriveItem {
  const DriveItem({
    required this.id,
    required this.name,
    required this.mimeType,
    required this.modifiedAt,
    this.link,
    this.content,
    this.size,
    this.parents = const [],
  });

  static const String folderMime = 'application/vnd.google-apps.folder';

  final String id;
  final String name;
  final String mimeType;
  final String modifiedAt;
  final String? link;
  final String? content;
  final int? size;
  final List<String> parents;

  bool get isFolder => mimeType == folderMime;

  factory DriveItem.fromJson(Map<String, dynamic> json) => DriveItem(
    id: _gString(json['id']),
    name: _gString(json['name']),
    mimeType: _gString(json['mime_type']),
    modifiedAt: _gString(json['modified_at']),
    link: _gNullableString(json['link']),
    content: _gNullableString(json['content']),
    size: _gNullableInt(json['size']),
    parents: (json['parents'] as List<dynamic>? ?? const [])
        .map((e) => e.toString())
        .toList(),
  );

  Map<String, dynamic> toJson() => {
    'id': id,
    'name': name,
    'mime_type': mimeType,
    'modified_at': modifiedAt,
    if (link != null) 'link': link,
    if (content != null) 'content': content,
    if (size != null) 'size': size,
    if (parents.isNotEmpty) 'parents': parents,
  };
}

class GoogleReply {
  const GoogleReply({
    required this.text,
    this.events = const [],
    this.mails = const [],
    this.files = const [],
    this.nextPageToken,
  });

  final String text;
  final List<CalendarEvent> events;
  final List<MailMessage> mails;
  final List<DriveItem> files;
  final String? nextPageToken;

  factory GoogleReply.fromJson(Map<String, dynamic> json) => GoogleReply(
    text: _gString(json['text']),
    events: (json['events'] as List<dynamic>? ?? const [])
        .map((e) => CalendarEvent.fromJson(_gMap(e)))
        .toList(),
    mails: (json['mails'] as List<dynamic>? ?? const [])
        .map((e) => MailMessage.fromJson(_gMap(e)))
        .toList(),
    files: (json['files'] as List<dynamic>? ?? const [])
        .map((e) => DriveItem.fromJson(_gMap(e)))
        .toList(),
    nextPageToken: _gNullableString(json['next_page_token']),
  );

  Map<String, dynamic> toJson() => {
    'text': text,
    'events': events.map((e) => e.toJson()).toList(),
    'mails': mails.map((e) => e.toJson()).toList(),
    'files': files.map((e) => e.toJson()).toList(),
    if (nextPageToken != null) 'next_page_token': nextPageToken,
  };
}
