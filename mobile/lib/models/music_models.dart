/// A saved item has a stable query. A resolved item has a server-local stream ID.
class MusicTrack {
  const MusicTrack({
    required this.id,
    required this.title,
    required this.query,
    this.channel,
    this.durationSecs,
  });

  final String id;
  final String title;
  final String query;
  final String? channel;
  final int? durationSecs;

  factory MusicTrack.fromJson(Map<String, dynamic> json) => MusicTrack(
    id: (json['track_id'] ?? json['id']) as String,
    title: json['title'] as String? ?? '음악',
    query: (json['query'] ?? json['url'] ?? json['title'] ?? '') as String,
    channel: json['channel'] as String?,
    durationSecs: json['duration_secs'] as int?,
  );
}

class MusicPlaylist {
  const MusicPlaylist(this.id, this.name, this.tracks);
  final String id;
  final String name;
  final List<MusicTrack> tracks;

  factory MusicPlaylist.fromJson(Map<String, dynamic> json) => MusicPlaylist(
    json['id'] as String,
    json['name'] as String,
    (json['tracks'] as List).map((item) => MusicTrack.fromJson(item)).toList(),
  );
}
