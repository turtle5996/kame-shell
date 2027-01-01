# kame-shell 모바일

`mobile/`에서 `flutter pub get`, `flutter analyze`, `flutter test`, `flutter build apk --debug`를 실행합니다.

## 서버 연결

설정에서 페어링한 뒤 **자동 서버 전환**을 열면 검색된 주소와 현재 연결을 확인할 수 있습니다. 주소를 추가하거나 손잡이를 끌어 우선순위를 바꿀 수 있습니다. 모든 주소에서 같은 접속 토큰을 사용하므로 신뢰할 수 있는 서버만 추가하세요. 목록에서 삭제한 주소는 직접 다시 추가할 때까지 자동 검색에서 제외됩니다.

## 푸시 알림

Firebase 설정이 없으면 로컬 알림을 사용합니다. 설정 파일은 버전 관리에서 제외됩니다.

- Android 앱 ID는 `com.kameshell.kame_mobile`입니다. Firebase에서 받은 `google-services.json`을 `android/app/`에 넣고 다시 빌드하면 Google 서비스 플러그인이 적용됩니다.
- iOS 번들 ID는 `com.kameshell.kameMobile`입니다. Xcode에서 `ios/Runner/GoogleService-Info.plist`를 Runner 타깃에 추가하고, 푸시 알림 권한이 포함된 프로비저닝 프로파일과 Firebase의 APNs 인증 키를 설정하세요.
- 서버에서도 같은 Firebase 프로젝트의 푸시 전송을 설정하세요. 앱의 **설정 → 알림** 하단에서 등록 상태를 확인할 수 있습니다. 메일과 일정은 서버에서 Google 항목 하나로 구독하고, 앱에서 표시하는 알림은 각 항목의 설정을 따릅니다.

## 음악과 통화

Google 탭이나 라이브 통화 상단의 음표 버튼으로 재생목록을 엽니다. Google 계정 연결 없이 곡 제목이나 YouTube 주소로 재생할 수 있습니다. 목록을 펼치면 곡이나 YouTube 재생목록 주소를 추가하고 곡을 삭제할 수 있습니다.

Android에서 음악은 시스템 미디어 출력으로 재생됩니다. 라이브 통화 중 **출력 기기**에서 통화 음성을 별도로 지정할 수 있습니다. Android 8.1 이하에서는 음성 파일이 시스템 미디어 출력을 따르며, PCM 음성에는 선택한 기기가 적용됩니다.
