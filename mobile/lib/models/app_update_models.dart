class AndroidUpdateInfo {
  AndroidUpdateInfo.fromJson(Map<String, dynamic> json)
    : versionName = json['version_name'] as String,
      versionCode = json['version_code'] as int,
      sha256 = json['sha256'] as String,
      sizeBytes = json['size_bytes'] as int,
      notes = json['notes'] as String,
      publishedAt = DateTime.parse(json['published_at'] as String);

  final String versionName;
  final int versionCode;
  final String sha256;
  final int sizeBytes;
  final String notes;
  final DateTime publishedAt;
}
