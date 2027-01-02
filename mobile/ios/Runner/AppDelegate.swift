import AVFoundation
import Flutter
import UIKit
import UserNotifications

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate {
  private var liveAudioBridge: LiveAudioBridge?

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    if #available(iOS 10.0, *) {
      UNUserNotificationCenter.current().delegate = self as UNUserNotificationCenterDelegate
    }
    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    let messenger = engineBridge.applicationRegistrar.messenger()
    liveAudioBridge = LiveAudioBridge(messenger: messenger)
  }

  override func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    willPresent notification: UNNotification,
    withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    if notification.request.identifier == LiveAudioBridge.callNotificationId {
      // Still (partly) in the foreground: list it in Notification Center without a banner.
      completionHandler([.list])
      return
    }
    super.userNotificationCenter(center, willPresent: notification, withCompletionHandler: completionHandler)
  }

  override func userNotificationCenter(
    _ center: UNUserNotificationCenter,
    didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    if response.notification.request.identifier == LiveAudioBridge.callNotificationId {
      if response.actionIdentifier == UNNotificationDefaultActionIdentifier {
        liveAudioBridge?.requestOpenCallUi()
      }
      completionHandler()
      return
    }
    super.userNotificationCenter(center, didReceive: response, withCompletionHandler: completionHandler)
  }
}

/// Turns microphone buffers of any rate and layout into 16-bit little-endian mono PCM.
/// Each output sample is the average of the time it covers, across buffers too
/// (same algorithm as `pcmChunker` in `ui/src/liveAudio.ts`).
private struct MicResampler {
  let sourceRate: Double
  private let span: Double
  private var sum = 0.0
  private var covered = 0.0

  init(from sourceRate: Double, to targetRate: Double) {
    self.sourceRate = sourceRate
    span = sourceRate / targetRate
  }

  mutating func process(_ buffer: AVAudioPCMBuffer, firstChannelOnly: Bool) -> Data {
    let frames = Int(buffer.frameLength)
    let totalChannels = Int(buffer.format.channelCount)
    let channels = firstChannelOnly ? min(1, totalChannels) : totalChannels
    var output = Data(capacity: (Int(Double(frames) / span) + 1) * 2)
    guard frames > 0, channels > 0, totalChannels > 0 else { return output }

    let interleaved = buffer.format.isInterleaved
    let stride = max(1, buffer.stride)

    if let floats = buffer.floatChannelData {
      if interleaved {
        let samples = floats[0]
        for frame in 0..<frames {
          var mixed = 0.0
          let base = frame * totalChannels
          for channel in 0..<channels { mixed += Double(samples[base + channel]) }
          push(mixed / Double(channels), into: &output)
        }
      } else {
        for frame in 0..<frames {
          var mixed = 0.0
          for channel in 0..<channels { mixed += Double(floats[channel][frame * stride]) }
          push(mixed / Double(channels), into: &output)
        }
      }
    } else if let ints = buffer.int16ChannelData {
      if interleaved {
        let samples = ints[0]
        for frame in 0..<frames {
          var mixed = 0.0
          let base = frame * totalChannels
          for channel in 0..<channels { mixed += Double(samples[base + channel]) / 32768.0 }
          push(mixed / Double(channels), into: &output)
        }
      } else {
        for frame in 0..<frames {
          var mixed = 0.0
          for channel in 0..<channels { mixed += Double(ints[channel][frame * stride]) / 32768.0 }
          push(mixed / Double(channels), into: &output)
        }
      }
    } else if let ints32 = buffer.int32ChannelData {
      if interleaved {
        let samples = ints32[0]
        for frame in 0..<frames {
          var mixed = 0.0
          let base = frame * totalChannels
          for channel in 0..<channels { mixed += Double(samples[base + channel]) / 2147483648.0 }
          push(mixed / Double(channels), into: &output)
        }
      } else {
        for frame in 0..<frames {
          var mixed = 0.0
          for channel in 0..<channels { mixed += Double(ints32[channel][frame * stride]) / 2147483648.0 }
          push(mixed / Double(channels), into: &output)
        }
      }
    }
    return output
  }

  private mutating func push(_ sample: Double, into output: inout Data) {
    let finiteSample = sample.isFinite ? sample : 0.0
    var left = 1.0
    while covered + left >= span {
      let used = span - covered
      let value = max(-1.0, min(1.0, (sum + finiteSample * used) / span))
      let bits = UInt16(bitPattern: Int16((value * 32767.0).rounded()))
      output.append(UInt8(truncatingIfNeeded: bits))
      output.append(UInt8(truncatingIfNeeded: bits >> 8))
      left -= used
      sum = 0
      covered = 0
    }
    sum += finiteSample * left
    covered += left
  }
}

private final class LiveAudioBridge: NSObject, FlutterStreamHandler, AVAudioPlayerDelegate {
  static let callNotificationId = "kame_live_call"
  private static let methodChannelName = "com.kameshell.kame_mobile/live_audio"
  private static let eventChannelName = "com.kameshell.kame_mobile/live_audio_mic"
  private static let defaultInputRate: Double = 16_000
  private static let defaultOutputRate: Double = 24_000

  private let methodChannel: FlutterMethodChannel
  private let eventChannel: FlutterEventChannel
  private var eventSink: FlutterEventSink?

  /// Serializes all AVAudioSession / AVAudioEngine lifecycle work off the main thread.
  /// Keeps main-thread UI responsive and prevents the classic AVAudioEngine dealloc <->
  /// IOUnitConfigurationChanged deadlock when notifications are posted synchronously.
  private let audioQueue = DispatchQueue(
    label: "com.kameshell.kame_mobile.live_audio",
    qos: .userInitiated
  )

  /// All fields below are owned exclusively by `audioQueue`.
  /// Created for each call once the session is active: an engine touched earlier keeps
  /// the input format of the inactive session, and its tap then never delivers audio.
  private var engine: AVAudioEngine?
  private var playerNode: AVAudioPlayerNode?
  private var outputVolume: Float = 1.0
  private var playerFormat: AVAudioFormat?
  private var configChangeObserver: NSObjectProtocol?
  private var sessionActive = false
  private var speakerphoneOn = true
  private var voiceProcessing = true
  private var interrupted = false
  private var recoveryAttempts = 0
  private var configChangesWithoutMic = 0
  private var callGeneration = 0
  private var engineGeneration = 0
  private var pendingRecoveryWorkItem: DispatchWorkItem?

  // Guarded by stateLock (the tap runs on an audio thread).
  private var resampler: MicResampler?
  private var receivedMicAudio = false

  private let stateLock = NSLock()
  private var isRunning = false
  private var isMuted = false
  private var inputSampleRate: Double = defaultInputRate
  private var outputSampleRate: Double = defaultOutputRate
  private var chunkBytes = 3200
  private var pendingPcm = Data()
  private var playbackGeneration = 0

  private var audioFileQueue: [(data: Data, generation: Int)] = []
  private var activeFilePlayer: AVAudioPlayer?

  init(messenger: FlutterBinaryMessenger) {
    methodChannel = FlutterMethodChannel(name: Self.methodChannelName, binaryMessenger: messenger)
    eventChannel = FlutterEventChannel(name: Self.eventChannelName, binaryMessenger: messenger)
    super.init()
    methodChannel.setMethodCallHandler { [weak self] call, result in
      self?.handleMethodCall(call, result: result)
    }
    eventChannel.setStreamHandler(self)
    observeAudioSession()
    // One left over from a run that was killed during a call.
    cancelCallNotification()
  }

  func requestOpenCallUi() {
    emitEvent(["type": "control", "action": "open_call_ui"])
  }

  func onListen(withArguments arguments: Any?, eventSink events: @escaping FlutterEventSink) -> FlutterError? {
    eventSink = events
    return nil
  }

  func onCancel(withArguments arguments: Any?) -> FlutterError? {
    eventSink = nil
    return nil
  }

  private func handleMethodCall(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    switch call.method {
    case "requestPermission":
      AVAudioSession.sharedInstance().requestRecordPermission { granted in
        DispatchQueue.main.async {
          result(granted)
        }
      }
    case "start":
      let args = call.arguments as? [String: Any]
      let inRate = Double((args?["inputSampleRate"] as? Int) ?? Int(Self.defaultInputRate))
      let outRate = Double((args?["outputSampleRate"] as? Int) ?? Int(Self.defaultOutputRate))
      let speakerphone = (args?["speakerphone"] as? Bool) ?? true
      audioQueue.async { [weak self] in
        guard let self = self else {
          DispatchQueue.main.async { result(nil) }
          return
        }
        do {
          try self.startAudio(inputRate: inRate, outputRate: outRate, speakerphone: speakerphone)
          DispatchQueue.main.async { result(nil) }
        } catch {
          self.stopAudio()
          DispatchQueue.main.async {
            result(FlutterError(code: "audio_start_failed", message: error.localizedDescription, details: nil))
          }
        }
      }
    case "playPcm":
      guard let args = call.arguments as? [String: Any],
            let typed = args["data"] as? FlutterStandardTypedData else {
        result(nil)
        return
      }
      let explicitRate = (args["sampleRate"] as? Int).map(Double.init)
      let pcmData = typed.data
      audioQueue.async { [weak self] in
        guard let self = self else { return }
        self.playPcm(data: pcmData, sampleRate: explicitRate ?? self.outputSampleRate)
      }
      result(nil)
    case "playAudioFile":
      guard let args = call.arguments as? [String: Any],
            let typed = args["data"] as? FlutterStandardTypedData else {
        result(nil)
        return
      }
      enqueueAudioFile(typed.data)
      result(nil)
    case "clearPlayback":
      audioQueue.async { [weak self] in
        self?.clearPlayback()
      }
      result(nil)
    case "setMuted":
      let muted = (call.arguments as? Bool) ?? false
      stateLock.lock()
      isMuted = muted
      stateLock.unlock()
      result(nil)
    case "setOutputVolume":
      let vol = (call.arguments as? NSNumber)?.floatValue ?? 1.0
      let clamped = max(0.0, min(2.0, vol))
      audioQueue.async { [weak self] in
        guard let self = self else { return }
        self.outputVolume = clamped
        self.playerNode?.volume = clamped
        DispatchQueue.main.async { result(nil) }
      }
    case "setSpeakerphone":
      let enabled = (call.arguments as? Bool) ?? true
      audioQueue.async { [weak self] in
        guard let self = self else { return }
        let changed = self.speakerphoneOn != enabled
        self.speakerphoneOn = enabled
        if self.sessionActive && changed {
          // Tear down the engine before changing AVAudioSession route/category so VPIO
          // does not fire a mid-flight IOUnitConfigurationChanged and stop the engine.
          self.pendingRecoveryWorkItem?.cancel()
          self.pendingRecoveryWorkItem = nil
          self.configChangesWithoutMic = 0
          self.recoverEngine(force: true)
        }
        DispatchQueue.main.async { result(nil) }
      }
    case "showCallNotification":
      let args = call.arguments as? [String: Any]
      showCallNotification(
        title: (args?["title"] as? String) ?? "라이브 통화 진행 중",
        body: (args?["body"] as? String) ?? "탭하여 통화 화면으로 돌아가기"
      )
      result(nil)
    case "cancelCallNotification":
      cancelCallNotification()
      result(nil)
    case "stop":
      audioQueue.async { [weak self] in
        self?.stopAudio()
        DispatchQueue.main.async { result(nil) }
      }
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  private func showCallNotification(title: String, body: String) {
    let content = UNMutableNotificationContent()
    content.title = title
    content.body = body
    UNUserNotificationCenter.current().add(
      UNNotificationRequest(identifier: Self.callNotificationId, content: content, trigger: nil)
    )
  }

  private func cancelCallNotification() {
    let center = UNUserNotificationCenter.current()
    center.removePendingNotificationRequests(withIdentifiers: [Self.callNotificationId])
    center.removeDeliveredNotifications(withIdentifiers: [Self.callNotificationId])
  }

  // Must run on `audioQueue`.
  private func startAudio(inputRate: Double, outputRate: Double, speakerphone: Bool) throws {
    stopAudio()

    callGeneration += 1
    inputSampleRate = inputRate
    outputSampleRate = outputRate
    speakerphoneOn = speakerphone
    voiceProcessing = true
    interrupted = false
    recoveryAttempts = 0
    configChangesWithoutMic = 0
    chunkBytes = max(2, Int(inputRate / 10.0) * 2) // 100ms 16-bit mono PCM

    try activateSession()

    stateLock.lock()
    pendingPcm.removeAll(keepingCapacity: true)
    isMuted = false
    isRunning = true
    playbackGeneration += 1
    stateLock.unlock()

    try startEngine()
  }

  /// Reflects `speakerphoneOn` directly in category options (`.defaultToSpeaker` on/off)
  /// so VPIO starts directly on the requested output route without ever needing a post-start
  /// `overrideOutputAudioPort` call that would trigger `AVAudioEngineConfigurationChange`.
  private func configureSession() throws {
    let session = AVAudioSession.sharedInstance()
    var options: AVAudioSession.CategoryOptions = [.allowBluetooth]
    if speakerphoneOn {
      options.insert(.defaultToSpeaker)
    }
    try session.setCategory(.playAndRecord, mode: .voiceChat, options: options)
    try? session.setPreferredIOBufferDuration(0.02)
  }

  /// Aligns the output port ONLY while `engine == nil` (before `buildEngine()`), and only
  /// when the current route does not already match.
  private func alignOutputPortIfNeeded() {
    let session = AVAudioSession.sharedInstance()
    let outputs = session.currentRoute.outputs
    let hasExternalOutput = outputs.contains { port in
      switch port.portType {
      case .bluetoothHFP, .bluetoothA2DP, .bluetoothLE,
           .headphones, .usbAudio, .carAudio, .airPlay:
        return true
      default:
        return false
      }
    }
    let isCurrentlySpeaker = outputs.contains { $0.portType == .builtInSpeaker }
    if !hasExternalOutput && speakerphoneOn {
      if !isCurrentlySpeaker {
        try? session.overrideOutputAudioPort(.speaker)
      }
    } else if isCurrentlySpeaker {
      try? session.overrideOutputAudioPort(.none)
    }
  }

  /// Must be called only while `engine == nil`.
  private func activateSession() throws {
    try configureSession()
    try AVAudioSession.sharedInstance().setActive(true)
    sessionActive = true
    alignOutputPortIfNeeded()
  }

  private static func describeRoute() -> String {
    let route = AVAudioSession.sharedInstance().currentRoute
    let ins = route.inputs.map(\.portType.rawValue).joined(separator: ",")
    let outs = route.outputs.map(\.portType.rawValue).joined(separator: ",")
    return "in=[\(ins)] out=[\(outs)]"
  }

  /// Echo cancellation needs the voice processing unit (the `.voiceChat` mode alone does not
  /// add it), but a call without it is better than none if a device refuses it.
  private func startEngine() throws {
    do {
      try buildEngine()
    } catch {
      guard voiceProcessing else { throw error }
      NSLog("[LiveAudio] buildEngine with VPIO failed, retrying without VPIO: \(error.localizedDescription)")
      voiceProcessing = false
      try buildEngine()
    }
  }

  private func buildEngine() throws {
    tearDownEngine()

    engineGeneration += 1
    let callGen = callGeneration
    let engGen = engineGeneration

    let engine = AVAudioEngine()
    let input = engine.inputNode
    let mainMixer = engine.mainMixerNode
    _ = engine.outputNode

    if voiceProcessing {
      try input.setVoiceProcessingEnabled(true)
      if #available(iOS 17.0, *) {
        // `speech` answers play outside of this engine and must stay audible.
        input.voiceProcessingOtherAudioDuckingConfiguration = .init(
          enableAdvancedDucking: false,
          duckingLevel: .min
        )
      }
    }

    guard let format = AVAudioFormat(
      commonFormat: .pcmFormatFloat32,
      sampleRate: outputSampleRate,
      channels: 1,
      interleaved: false
    ) else {
      throw Self.failure("재생 형식을 만들 수 없습니다.")
    }

    let player = AVAudioPlayerNode()
    engine.attach(player)
    engine.connect(player, to: mainMixer, format: format)

    let inputFormat = input.outputFormat(forBus: 0)
    NSLog("[LiveAudio] buildEngine vpio=\(voiceProcessing) speaker=\(speakerphoneOn) inputFormat=\(inputFormat) route=\(Self.describeRoute())")
    guard inputFormat.sampleRate > 0, inputFormat.channelCount > 0 else {
      throw Self.failure("마이크 입력을 사용할 수 없습니다.")
    }

    stateLock.lock()
    resampler = nil
    receivedMicAudio = false
    stateLock.unlock()

    // Register BEFORE prepare/start with `queue: nil` so the posting thread
    // (AVAudioEngine's internal queue) never blocks waiting on another queue.
    configChangeObserver = NotificationCenter.default.addObserver(
      forName: .AVAudioEngineConfigurationChange,
      object: engine,
      queue: nil
    ) { [weak self, weak engine] _ in
      self?.audioQueue.async {
        guard let self = self,
              self.callGeneration == callGen,
              self.engineGeneration == engGen,
              let engine = engine,
              self.engine === engine else { return }
        NSLog("[LiveAudio] configChange running=\(engine.isRunning) vpio=\(self.voiceProcessing) route=\(Self.describeRoute())")
        if !engine.isRunning {
          self.handleEngineStoppedUnexpectedly()
        }
      }
    }

    // Beyond the first channel, voice processing only gives unprocessed signals.
    let firstChannelOnly = voiceProcessing
    // Without a format the tap takes whatever the hardware gives, which cannot mismatch.
    input.installTap(onBus: 0, bufferSize: 2048, format: nil) { [weak self] buffer, _ in
      self?.processMicBuffer(buffer, firstChannelOnly: firstChannelOnly)
    }

    self.engine = engine
    player.volume = outputVolume
    playerNode = player
    playerFormat = format

    engine.prepare()
    do {
      try engine.start()
    } catch {
      NSLog("[LiveAudio] engine.start failed vpio=\(voiceProcessing): \(error.localizedDescription)")
      tearDownEngine()
      throw error
    }
    player.play()
    NSLog("[LiveAudio] engine started running=\(engine.isRunning) vpio=\(voiceProcessing) route=\(Self.describeRoute())")

    watchForMicAudio(of: engine, callGen: callGen, engineGen: engGen)
  }

  private func tearDownEngine() {
    if let observer = configChangeObserver {
      NotificationCenter.default.removeObserver(observer)
      configChangeObserver = nil
    }
    guard let engine = engine else { return }
    let player = playerNode
    self.engine = nil
    playerNode = nil
    playerFormat = nil
    engine.inputNode.removeTap(onBus: 0)
    player?.stop()
    engine.stop()
    engine.reset()
  }

  private func handleEngineStoppedUnexpectedly() {
    stateLock.lock()
    let runningNow = isRunning
    let received = receivedMicAudio
    stateLock.unlock()
    guard runningNow, !interrupted else { return }

    if !received {
      configChangesWithoutMic += 1
      if voiceProcessing && configChangesWithoutMic >= 2 {
        NSLog("[LiveAudio] VPIO stopped \(configChangesWithoutMic)x before mic audio; falling back to non-VPIO")
        voiceProcessing = false
        configChangesWithoutMic = 0
        scheduleRecovery(after: 0.25, force: true)
        return
      }
      if !voiceProcessing && configChangesWithoutMic >= 3 {
        emitEvent(["type": "error", "message": "오디오 장치가 반복해서 중단되어 마이크에 연결하지 못했습니다."])
        return
      }
    } else {
      configChangesWithoutMic = 0
    }
    scheduleRecovery(after: 0.25, force: true)
  }

  /// An engine can run without its tap ever being called. Try once more without voice
  /// processing, then say so instead of leaving a silent call open.
  private func watchForMicAudio(of watched: AVAudioEngine, callGen: Int, engineGen: Int) {
    let delay: TimeInterval = voiceProcessing ? 1.5 : 3.0
    audioQueue.asyncAfter(deadline: .now() + delay) { [weak self, weak watched] in
      guard let self = self,
            self.callGeneration == callGen,
            self.engineGeneration == engineGen,
            let watched = watched,
            self.engine === watched,
            !self.interrupted else { return }
      self.stateLock.lock()
      let runningNow = self.isRunning
      let received = self.receivedMicAudio
      self.stateLock.unlock()
      guard runningNow, !received else { return }
      NSLog("[LiveAudio] mic timeout engineRunning=\(watched.isRunning) vpio=\(self.voiceProcessing) route=\(Self.describeRoute())")
      if self.voiceProcessing {
        self.voiceProcessing = false
        self.configChangesWithoutMic = 0
        self.recoverEngine(force: true)
      } else {
        self.emitEvent(["type": "error", "message": "마이크에서 소리가 들어오지 않습니다. 다른 앱이 마이크를 사용 중인지 확인해 주세요."])
      }
    }
  }

  private func observeAudioSession() {
    let center = NotificationCenter.default
    let session = AVAudioSession.sharedInstance()
    // Always pass `queue: nil` and hop to `audioQueue` asynchronously so the posting
    // thread never synchronously blocks on main or audioQueue.
    center.addObserver(
      forName: AVAudioSession.interruptionNotification, object: session, queue: nil
    ) { [weak self] note in
      let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
      guard let raw = raw, let type = AVAudioSession.InterruptionType(rawValue: raw) else { return }
      self?.audioQueue.async {
        guard let self = self else { return }
        self.interrupted = type == .began
        if type == .ended { self.recoverEngine(force: true) }
      }
    }
    center.addObserver(
      forName: AVAudioSession.routeChangeNotification, object: session, queue: nil
    ) { [weak self] note in
      let raw = note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt
      let reason = raw.flatMap(AVAudioSession.RouteChangeReason.init(rawValue:))
      self?.audioQueue.async {
        guard let self = self, self.sessionActive else { return }
        // Only rebuild on external hardware connect/disconnect; `.categoryChange` and
        // `.override` are caused by our own session configuration.
        if reason == .newDeviceAvailable || reason == .oldDeviceUnavailable {
          NSLog("[LiveAudio] external route change reason=\(String(describing: reason?.rawValue)) route=\(Self.describeRoute())")
          self.scheduleRecovery(after: 0.25, force: true)
        }
      }
    }
    center.addObserver(
      forName: AVAudioSession.mediaServicesWereResetNotification, object: session, queue: nil
    ) { [weak self] _ in
      self?.audioQueue.async {
        self?.recoverEngine(force: true)
      }
    }
    // The end of an interruption is not always announced.
    center.addObserver(
      forName: UIApplication.didBecomeActiveNotification, object: nil, queue: nil
    ) { [weak self] _ in
      self?.audioQueue.async {
        guard let self = self else { return }
        self.interrupted = false
        self.recoverEngine()
      }
    }
  }

  private func scheduleRecovery(after delay: TimeInterval, force: Bool = false) {
    pendingRecoveryWorkItem?.cancel()
    let gen = callGeneration
    let work = DispatchWorkItem { [weak self] in
      guard let self = self, self.callGeneration == gen else { return }
      self.pendingRecoveryWorkItem = nil
      self.recoverEngine(force: force)
    }
    pendingRecoveryWorkItem = work
    audioQueue.asyncAfter(deadline: .now() + delay, execute: work)
  }

  /// Brings the engine back if the system stopped it (route change, interruption). The
  /// hardware format may be another one now, so it is built anew.
  private func recoverEngine(force: Bool = false) {
    stateLock.lock()
    let runningNow = isRunning
    stateLock.unlock()
    guard runningNow, !interrupted, force || engine?.isRunning != true else { return }
    do {
      // Tear down the existing engine BEFORE reconfiguring AVAudioSession so session
      // changes cannot trigger IOUnitConfigurationChanged on the old engine.
      tearDownEngine()
      try activateSession()
      try startEngine()
      recoveryAttempts = 0
    } catch {
      recoveryAttempts += 1
      if recoveryAttempts < 5 {
        scheduleRecovery(after: 0.6, force: true)
      } else {
        recoveryAttempts = 0
        emitEvent(["type": "error", "message": "오디오 장치를 다시 시작하지 못했습니다: \(error.localizedDescription)"])
      }
    }
  }

  private static func failure(_ message: String) -> NSError {
    NSError(domain: "LiveAudioBridge", code: -1, userInfo: [NSLocalizedDescriptionKey: message])
  }

  private func processMicBuffer(_ buffer: AVAudioPCMBuffer, firstChannelOnly: Bool) {
    let sourceRate = buffer.format.sampleRate
    guard buffer.frameLength > 0, sourceRate > 0 else { return }

    var chunksToEmit: [(Data, Double)] = []
    var isFirstBuffer = false
    stateLock.lock()
    guard isRunning else {
      stateLock.unlock()
      return
    }
    if !receivedMicAudio {
      receivedMicAudio = true
      isFirstBuffer = true
    }
    if resampler?.sourceRate != sourceRate {
      resampler = MicResampler(from: sourceRate, to: inputSampleRate)
    }
    if let pcm = resampler?.process(buffer, firstChannelOnly: firstChannelOnly) {
      pendingPcm.append(pcm)
    }
    while pendingPcm.count >= chunkBytes {
      let rawChunk = Data(pendingPcm.prefix(chunkBytes))
      pendingPcm.removeFirst(chunkBytes)
      if isMuted {
        chunksToEmit.append((Data(count: chunkBytes), 0.0))
      } else {
        chunksToEmit.append((rawChunk, Self.computeLevel(rawChunk)))
      }
    }
    stateLock.unlock()

    if isFirstBuffer {
      NSLog("[LiveAudio] first mic buffer rate=\(sourceRate) ch=\(buffer.format.channelCount) frames=\(buffer.frameLength) format=\(buffer.format.commonFormat.rawValue) interleaved=\(buffer.format.isInterleaved)")
    }

    for (pcm, level) in chunksToEmit {
      emitEvent([
        "type": "mic",
        "pcm": FlutterStandardTypedData(bytes: pcm),
        "level": level,
      ])
    }
  }

  private func playPcm(data: Data, sampleRate: Double) {
    stateLock.lock()
    let runningNow = isRunning
    stateLock.unlock()
    guard runningNow, data.count >= 2, sampleRate > 0,
          let engine = engine, engine.isRunning,
          let player = playerNode, let format = playerFormat else { return }

    let samples: [Float] = data.withUnsafeBytes { raw in
      (0..<(data.count / 2)).map { i in
        let bits = UInt16(raw[i * 2]) | (UInt16(raw[i * 2 + 1]) << 8)
        return Float(Int16(bitPattern: bits)) / 32768.0
      }
    }

    // Audio of another rate is converted to that of the player: reconnecting the player
    // of a running engine would drop what is queued, and can raise an exception.
    let step = sampleRate / format.sampleRate
    let frameCount = max(1, Int(Double(samples.count) / step))
    guard let buffer = AVAudioPCMBuffer(
      pcmFormat: format,
      frameCapacity: AVAudioFrameCount(frameCount)
    ), let channel = buffer.floatChannelData?[0] else {
      return
    }
    buffer.frameLength = AVAudioFrameCount(frameCount)
    for i in 0..<frameCount {
      let position = Double(i) * step
      let index = min(Int(position), samples.count - 1)
      let next = min(index + 1, samples.count - 1)
      let fraction = Float(position - Double(index))
      channel[i] = samples[index] + (samples[next] - samples[index]) * fraction
    }

    player.scheduleBuffer(buffer, completionHandler: nil)
    if !player.isPlaying {
      player.play()
    }
  }

  private func enqueueAudioFile(_ data: Data) {
    stateLock.lock()
    guard isRunning else {
      stateLock.unlock()
      return
    }
    let gen = playbackGeneration
    audioFileQueue.append((data: data, generation: gen))
    let shouldStart = activeFilePlayer == nil
    stateLock.unlock()

    if shouldStart {
      playNextAudioFile()
    }
  }

  private func playNextAudioFile() {
    stateLock.lock()
    while !audioFileQueue.isEmpty {
      let next = audioFileQueue.removeFirst()
      if !isRunning || next.generation != playbackGeneration {
        continue
      }
      stateLock.unlock()
      do {
        let player = try AVAudioPlayer(data: next.data)
        player.delegate = self
        player.prepareToPlay()
        stateLock.lock()
        if !isRunning || next.generation != playbackGeneration {
          stateLock.unlock()
          return
        }
        activeFilePlayer = player
        stateLock.unlock()
        player.play()
        return
      } catch {
        emitEvent(["type": "error", "message": "Speech playback failed: \(error.localizedDescription)"])
        stateLock.lock()
      }
    }
    activeFilePlayer = nil
    stateLock.unlock()
  }

  func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
    stateLock.lock()
    if activeFilePlayer === player {
      activeFilePlayer = nil
    }
    stateLock.unlock()
    playNextAudioFile()
  }

  func audioPlayerDecodeErrorDidOccur(_ player: AVAudioPlayer, error: Error?) {
    stateLock.lock()
    if activeFilePlayer === player {
      activeFilePlayer = nil
    }
    stateLock.unlock()
    playNextAudioFile()
  }

  private func clearPlayback() {
    stateLock.lock()
    playbackGeneration += 1
    let runningNow = isRunning
    audioFileQueue.removeAll()
    let filePlayer = activeFilePlayer
    activeFilePlayer = nil
    stateLock.unlock()

    filePlayer?.stop()
    playerNode?.stop()
    if runningNow && engine?.isRunning == true {
      playerNode?.play()
    }
  }

  private func stopAudio() {
    callGeneration += 1
    engineGeneration += 1
    configChangesWithoutMic = 0
    pendingRecoveryWorkItem?.cancel()
    pendingRecoveryWorkItem = nil

    stateLock.lock()
    isRunning = false
    isMuted = false
    playbackGeneration += 1
    pendingPcm.removeAll(keepingCapacity: false)
    audioFileQueue.removeAll()
    let filePlayer = activeFilePlayer
    activeFilePlayer = nil
    stateLock.unlock()

    filePlayer?.stop()
    tearDownEngine()
    cancelCallNotification()

    if sessionActive {
      sessionActive = false
      try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
    }
  }

  private func emitEvent(_ event: [String: Any]) {
    DispatchQueue.main.async { [weak self] in
      self?.eventSink?(event)
    }
  }

  private static func computeLevel(_ pcm: Data) -> Double {
    let sampleCount = pcm.count / 2
    guard sampleCount > 0 else { return 0.0 }
    var sumSq = 0.0
    pcm.withUnsafeBytes { raw in
      let base = raw.bindMemory(to: UInt8.self)
      for i in 0..<sampleCount {
        let lo = UInt16(base[i * 2])
        let hi = UInt16(base[i * 2 + 1])
        let sample = Int16(bitPattern: lo | (hi << 8))
        let normalized = Double(sample) / 32768.0
        sumSq += normalized * normalized
      }
    }
    return min(1.0, sqrt(sumSq / Double(sampleCount)) * 5.0)
  }
}
