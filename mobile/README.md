# kame_mobile

`kame-shell` 모바일 앱 (Flutter · Android / iOS).

## 빠른 시작

```sh
flutter pub get
flutter run
```

### 릴리스 빌드

```sh
# Android APK → build/app/outputs/flutter-apk/app-release.apk
flutter build apk --release

# iOS (macOS + Xcode)
flutter build ios --release
```

## Firebase(FCM) 푸시 알림 설정

백그라운드 푸시 알림을 사용하려면 아래 파일을 로컬에 배치한 뒤 빌드해야 합니다. (`.gitignore`로 Git 커밋에서 제외됨)

- Android (`com.kameshell.kame_mobile`): `android/app/google-services.json`
- iOS (`com.kameshell.kameMobile`): `ios/Runner/GoogleService-Info.plist`

전체 Firebase 설정, 서버 서비스 계정 키 등록, 멀티 서버 페일오버 가이드는 [docs/MOBILE_SETUP.md](../docs/MOBILE_SETUP.md)를 참고하세요.
