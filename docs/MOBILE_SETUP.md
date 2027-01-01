# 모바일 앱 & 푸시 알림(FCM) 설정 가이드

`kame-shell` 모바일 앱(`mobile/`)은 Flutter 기반(Android · iOS)으로, `kame-core` 서버와 연동해 채팅, 실시간 음성 통화, 음악 재생, 도구 권한 승인, 멀티 서버 자동 페일오버, 백그라운드 푸시 알림(FCM)을 제공합니다.

---

## 1. 사전 준비

- **Flutter SDK** (stable 채널)
- **Android 빌드:** Android Studio 또는 Android SDK + JDK 17+
- **iOS 빌드:** macOS + Xcode + CocoaPods
- **실행 중인 `kame-core` 서버** 1대 이상 (Tailscale 등 모바일에서 접근 가능한 주소 권장)

---

## 2. Firebase(FCM) 푸시 알림 설정

앱이 완전히 종료된 상태나 절전 모드에서도 알림(도구 승인 요청, AI 응답 완료, 워커 완료, 자동화 결과, 노드 오프라인, 메일·일정 알림 등)을 받으려면 Firebase Cloud Messaging(FCM) 설정이 필요합니다.

> **비용:** Firebase Spark(무료) 요금제로 무제한 사용 가능하며 카드 등록이 필요하지 않습니다.
> **범위:** 개인 기기 여러 대는 한 번만 설정하면 됩니다. 단, 서비스 계정 키는 비공개 비밀 키이므로 Git에 커밋하지 않으며, 다른 사용자가 별도 서버를 운영할 때는 각자 Firebase 프로젝트를 생성해 설정해야 합니다.

### 2-1. Firebase 프로젝트 생성
1. [Firebase 콘솔](https://console.firebase.google.com/)에 접속해 **프로젝트 만들기**를 클릭합니다.
2. 프로젝트 이름(예: `kame-shell`)을 입력하고 생성합니다. *(Google 애널리틱스는 꺼도 무방합니다.)*

### 2-2. Android 앱 등록 (`google-services.json`)
1. 프로젝트 홈에서 **앱 추가 → Android 아이콘**을 선택합니다.
2. **Android 패키지 이름**에 정확히 아래 값을 입력합니다.
   ```text
   com.kameshell.kame_mobile
   ```
3. **앱 등록** 후 `google-services.json`을 다운로드해 아래 경로에 복사합니다.
   ```text
   mobile/android/app/google-services.json
   ```
   *(이후 콘솔의 SDK 추가 단계는 이미 프로젝트에 반영되어 있으므로 건너뛰면 됩니다.)*

### 2-3. iOS 앱 등록 (`GoogleService-Info.plist`)
1. 같은 Firebase 프로젝트 홈에서 **앱 추가 → Apple(iOS) 아이콘**을 선택합니다.
2. **Apple 번들 ID**에 정확히 아래 값을 입력합니다.
   ```text
   com.kameshell.kameMobile
   ```
3. `GoogleService-Info.plist`를 다운로드해 아래 경로에 복사합니다.
   ```text
   mobile/ios/Runner/GoogleService-Info.plist
   ```
4. **iOS 백그라운드 푸시(APNs) 활성화** *(Apple Developer 유료 계정 필요)*:
   - Apple Developer 콘솔에서 **APNs 인증 키(`.p8`)**를 발급받습니다.
   - Firebase 콘솔 → **⚙️ 프로젝트 설정 → 클라우드 메시징 → Apple 앱 구성**에 `.p8` 키, Key ID, Team ID를 업로드합니다.
   - *(유료 계정이 없어도 `GoogleService-Info.plist`만 두면 빌드는 가능하며, 추후 `.p8` 키를 등록하면 코드 수정 없이 바로 동작합니다.)*

### 2-4. 서버 발송용 서비스 계정 키 발급
1. Firebase 콘솔 왼쪽 상단 **⚙️ 프로젝트 설정 → 서비스 계정** 탭으로 이동합니다.
2. 아래쪽 **새 비공개 키 생성**을 클릭해 `.json` 파일을 다운로드합니다. *(상단 언어 선택은 예제 코드 표시용이므로 무엇을 골라도 키 내용은 동일합니다.)*
3. 다운로드한 JSON을 서버에 등록합니다 (둘 중 하나 선택):
   - **앱 / 웹 UI에서 등록 (권장):** 설정 → 알림(푸시) 화면에서 서비스 계정 JSON 내용을 붙여 넣거나 파일로 등록
   - **API로 등록:** `POST /push/config`로 JSON 내용 전송
   - **파일 직접 배치:** `<데이터 폴더>/fcm-service-account.json`에 저장 후 `kame-core` 재시작
     - macOS: `~/Library/Application Support/kame-shell/fcm-service-account.json`
     - Linux: `~/.local/share/kame-shell/fcm-service-account.json`
     - Windows: `%APPDATA%\kame-shell\fcm-service-account.json`

### 2-5. 멀티 서버 자동 동기화
- 서비스 계정 설정과 등록된 모바일 기기 토큰은 연결된 모든 `kame-core` 서버 간에 **자동 동기화**됩니다.
- 허브 서버가 꺼져 있더라도 살아있는 다른 `kame-core` 서버가 자체적으로 FCM 푸시를 발송하므로, 서버가 1대라도 살아 있으면 알림이 정상 도착합니다.

---

## 3. 모바일 앱 빌드 및 설치

```sh
cd mobile
flutter pub get

# Android APK 빌드 (설치 파일 생성)
flutter build apk --release
# 생성 경로: mobile/build/app/outputs/flutter-apk/app-release.apk

# 연결된 Android 기기에 바로 설치
flutter install

# iOS 빌드 (macOS + Xcode 필요)
flutter build ios --release
```

> Firebase 설정 파일(`google-services.json`, `GoogleService-Info.plist`)이 없어도 앱 자체는 빌드·실행되지만, 백그라운드 FCM 푸시 알림은 비활성화됩니다.

---

## 4. 앱 초기 연결 및 설정

1. **서버 연결:**
   - 서버에서 페어링 코드를 발급(`kame pair` 또는 데스크톱 앱 **설정 → 서버**)한 뒤, 모바일 앱에서 QR 스캔 또는 `kame://pair?...` 코드를 붙여 넣어 연결합니다.
2. **멀티 서버 자동 페일오버:**
   - 연결된 서버에 다른 `kame-core` 노드가 묶여 있으면 모바일 앱이 페일오버 서버 목록을 자동으로 받아 저장합니다.
   - **설정 → 페일오버 서버**에서 목록을 확인하거나 수동으로 추가할 수 있으며, 현재 서버가 응답하지 않으면 살아있는 다른 서버로 자동 전환됩니다.
3. **푸시 알림 확인:**
   - 앱 최초 실행 시 알림 권한을 허용합니다.
   - 데스크톱/모바일 **설정 → 알림**에서 **테스트 알림 보내기**(`POST /push/test`)로 수신 여부를 바로 확인할 수 있습니다.

---

## 5. 보안 및 Git 관리 주의사항

아래 파일들은 비밀 키 또는 프로젝트별 설정을 포함하므로 **절대 Git에 커밋하지 않습니다.**

- `mobile/android/app/google-services.json` (`mobile/.gitignore`에 등록됨)
- `mobile/ios/Runner/GoogleService-Info.plist` (`mobile/.gitignore`에 등록됨)
- `*-firebase-adminsdk-*.json` / `fcm-service-account.json` (서버 데이터 폴더에만 보관)
