# kame-shell 모바일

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

검증 명령: `flutter analyze`, `flutter test`, `flutter build apk --debug`.

## 서버 연결

설정에서 페어링한 뒤 **자동 서버 전환**을 열면 검색된 주소와 현재 연결을 확인할 수 있습니다. 주소를 추가하거나 손잡이를 끌어 우선순위를 바꿀 수 있습니다. 목록에서 삭제한 주소는 직접 다시 추가할 때까지 자동 검색에서 제외됩니다.

## Firebase(FCM) 푸시 알림 설정

Firebase 설정이 없으면 로컬 알림을 사용합니다. 백그라운드 푸시 알림을 사용하려면 아래 파일을 로컬에 배치한 뒤 빌드해야 합니다. (`.gitignore`로 Git 커밋에서 제외됨)

- Android (`com.kameshell.kame_mobile`): `android/app/google-services.json`
- iOS (`com.kameshell.kameMobile`): `ios/Runner/GoogleService-Info.plist`
- 서버에서도 같은 Firebase 프로젝트의 푸시 전송을 설정하세요. 앱의 **설정 → 알림** 하단에서 등록 상태를 확인할 수 있습니다.

전체 Firebase 설정, 서버 서비스 계정 키 등록, 멀티 서버 페일오버 가이드는 [docs/MOBILE_SETUP.md](../docs/MOBILE_SETUP.md)를 참고하세요.

## 음악과 통화

Google(라이프) 탭이나 라이브 통화 상단의 음표 버튼으로 재생목록을 엽니다. Google 계정 연결 없이 곡 제목이나 YouTube 주소로 재생할 수 있습니다. 목록을 펼치면 곡이나 YouTube 재생목록 주소를 추가하고 곡을 삭제할 수 있습니다.

Android에서 음악은 시스템 미디어 출력으로 재생됩니다. 라이브 통화 중 **출력 기기**에서 통화 음성을 별도로 지정할 수 있습니다. Android 8.1 이하에서는 음성 파일이 시스템 미디어 출력을 따르며, PCM 음성에는 선택한 기기가 적용됩니다.
