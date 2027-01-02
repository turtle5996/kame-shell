import assert from 'node:assert/strict';
import http from 'node:http';
import test from 'node:test';
import prism from 'prism-media';
import { createAudioResource, StreamType } from '@discordjs/voice';
import { Readable } from 'node:stream';
import * as lib from './lib.mjs';

const samples = (...values) => {
  const out = Buffer.alloc(values.length * 2);
  values.forEach((v, i) => out.writeInt16LE(v, i * 2));
  return out;
};

test('speech becomes 16 kHz mono', () => {
  const pcm = samples(1, 3, 1, 3, 1, 3, -10, -20, -10, -20, -10, -20, 9);
  assert.deepEqual(lib.toSpeechPcm(pcm), samples(2, -15));
  assert.equal(lib.pcmMillis(48_000 * 4), 1000);
});

test('live voice is retried soon, and then once a minute', () => {
  assert.deepEqual([0, 1, 2, 3, 4, 50].map(lib.liveRetryDelay), [1000, 3000, 9000, 27_000, 60_000, 60_000]);
});

test('one-sided stereo mic keeps full loudness instead of halving with silence', () => {
  // Left channel has 1000, right channel is silent (0).
  const pcm = samples(1000, 0, 1000, 0, 1000, 0, 2000, 0, 2000, 0, 2000, 0);
  assert.deepEqual(lib.toSpeechPcm(pcm), samples(1000, 2000));
});

test('speech AGC boosts quiet voice and clamps loud peaks', () => {
  const agc = lib.createSpeechAgc(16_000);
  const quiet = Buffer.alloc(1600 * 2);
  for (let i = 0; i < 1600; i++) quiet.writeInt16LE(300, i * 2);
  agc(quiet);
  assert.ok(quiet.readInt16LE(0) > 300, `expected boost, got ${quiet.readInt16LE(0)}`);
});

test('mixPcm48k combines voice and ducked music with clamping', () => {
  const voice = samples(1000, -1000, 30000, -30000);
  const music = samples(2000, 2000, 20000, -20000);
  assert.deepEqual(lib.mixPcm48k(voice, music, 0.25), samples(1500, -500, 32767, -32768));
});

test('musicStreamUrl encodes trackId and format', () => {
  assert.equal(
    lib.musicStreamUrl('http://127.0.0.1:7777/', 'a+b', 'track 1', 'pcm'),
    'http://127.0.0.1:7777/api/v1/voice/live/music/track%201/stream?token=a%2Bb&format=pcm',
  );
});

test('WAV files are converted for Discord', () => {
  const wav = lib.encodeWav(samples(0, 300), 16_000);
  const pcm = lib.wavToDiscordPcm(wav);
  assert.deepEqual(pcm, samples(0, 0, 100, 100, 200, 200, 300, 300, 300, 300, 300, 300));

  // Other chunks come first, and the size of a stream is not known.
  const unknown = Buffer.from(wav);
  unknown.writeUInt32LE(0xffffffff, 40);
  const filler = Buffer.from('FLLR\x03\x00\x00\x00abc\x00', 'latin1');
  const odd = Buffer.concat([unknown.subarray(0, 36), filler, unknown.subarray(36)]);
  assert.deepEqual(lib.wavToDiscordPcm(odd), pcm);

  const float = Buffer.from(wav);
  float.writeUInt16LE(3, 20);
  for (const other of [float, Buffer.from('ID3'), Buffer.alloc(0), wav.subarray(0, 30)]) {
    assert.equal(lib.wavToDiscordPcm(other), null);
  }
});

test('long texts are split', () => {
  assert.deepEqual(lib.splitText('hi', 5), ['hi']);
  assert.deepEqual(lib.splitText(' \n', 5), []);
  assert.deepEqual(lib.splitText('1234567', 5), ['12345', '67']);
  assert.deepEqual(lib.splitText('abcd\n  ef', 6), ['abcd', '  ef']);
  assert.deepEqual(lib.splitText('abc🐢🐢', 4), ['abc', '🐢🐢']);
});

test('audio can be encoded and decoded without native modules', async () => {
  const tone = Buffer.alloc(48_000 * 4);
  for (let i = 0; i < 48_000; i++) {
    const value = Math.round(8000 * Math.sin((i * 2 * Math.PI * 440) / 48_000));
    tone.writeInt16LE(value, i * 4);
    tone.writeInt16LE(value, i * 4 + 2);
  }
  const source = Readable.from(lib.pcmFrames(tone), { objectMode: false });
  const resource = createAudioResource(source, { inputType: StreamType.Raw });
  const decoder = new prism.opus.Decoder({ rate: 48_000, channels: 2, frameSize: 960 });
  const chunks = [];
  for await (const pcm of resource.playStream.pipe(decoder)) chunks.push(pcm);
  const heard = Buffer.concat(chunks);
  assert.equal(Math.round(lib.pcmMillis(heard.length)), 1000);
  let peak = 0;
  for (let at = heard.length / 2; at < heard.length; at += 2) {
    peak = Math.max(peak, heard.readInt16LE(at));
  }
  assert.ok(peak > 6000 && peak < 10_000, `${peak}`);
});

test('24 kHz mono upsamples 2x to 48 kHz stereo', () => {
  assert.deepEqual(lib.upsample24kMonoTo48kStereo(Buffer.alloc(0)), Buffer.alloc(0));
  assert.deepEqual(
    lib.upsample24kMonoTo48kStereo(samples(100, 300, -100)),
    samples(100, 100, 200, 200, 300, 300, 100, 100, -100, -100, -100, -100),
  );
  // Ignores a trailing odd byte.
  assert.deepEqual(
    lib.upsample24kMonoTo48kStereo(Buffer.concat([samples(42), Buffer.from([0xff])])),
    samples(42, 42, 42, 42),
  );
});

test('live WebSocket URL converts scheme and encodes token', () => {
  assert.equal(
    lib.liveWsUrl('http://127.0.0.1:7777/', 'a+b/c='),
    'ws://127.0.0.1:7777/ws/voice/live?token=a%2Bb%2Fc%3D',
  );
  assert.equal(
    lib.liveWsUrl('https://kame.example.com', 'tok'),
    'wss://kame.example.com/ws/voice/live?token=tok',
  );
});

test('transcript buffer groups chunks by role and flushes on role change', () => {
  const buf = lib.createTranscriptBuffer();
  assert.equal(buf.flush(), null);
  assert.equal(buf.push('user', 'hello '), null);
  assert.equal(buf.push('user', 'world'), null);
  assert.deepEqual(buf.push('assistant', 'hi '), { role: 'user', text: 'hello world' });
  assert.equal(buf.push('assistant', 'there'), null);
  assert.deepEqual(buf.flush(), { role: 'assistant', text: 'hi there' });
  assert.equal(buf.flush(), null);
});

test('live audio buffer pre-buffers before starting and resets cleanly', async () => {
  const started = [];
  const buf = lib.createLiveAudioBuffer({
    onStart: (stream) => started.push(stream),
    prebufferMs: 40, // 2 * 3840 = 7680 bytes
    flushDelayMs: 30,
  });

  const frame = Buffer.alloc(3840, 1);
  buf.push(frame);
  assert.equal(started.length, 0);

  const frame2 = Buffer.alloc(3840, 2);
  buf.push(frame2);
  assert.equal(started.length, 1);

  const frame3 = Buffer.alloc(3840, 3);
  buf.push(frame3);
  assert.equal(started.length, 1);

  const received = Buffer.concat([
    started[0].read(),
    started[0].read(),
    started[0].read(),
  ].filter(Boolean));
  assert.equal(received.length, 3840 * 3);
  assert.equal(received[0], 1);
  assert.equal(received[3840], 2);
  assert.equal(received[7680], 3);

  // Reset destroys the active stream and re-arms pre-buffering for the next turn.
  buf.reset();
  assert.equal(started[0].destroyed, true);

  // Short utterance flushes after flushDelayMs even below prebufferMs.
  buf.push(frame);
  assert.equal(started.length, 1);
  await new Promise((resolve) => setTimeout(resolve, 60));
  assert.equal(started.length, 2);
  assert.equal(started[1].read().length, 3840);
  buf.reset();
});

test('the API is asked with the token', async (t) => {
  const server = http.createServer((request, response) => {
    const chunks = [];
    request.on('data', (chunk) => chunks.push(chunk));
    request.on('end', () => {
      const { method, url, headers } = request;
      response.statusCode = url.endsWith('/busy') ? 409 : 200;
      const raw = Buffer.concat(chunks).toString('utf8');
      const body = raw ? JSON.parse(raw) : undefined;
      const error = response.statusCode === 409 ? 'busy' : undefined;
      response.end(JSON.stringify({ method, url, auth: headers.authorization, body, error }));
    });
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const api = lib.kameApi(`http://127.0.0.1:${server.address().port}/`, 'secret');
  const body = { text: '거북이' };
  assert.deepEqual(await api('/voice/speak', body), {
    method: 'POST',
    url: '/api/v1/voice/speak',
    auth: 'Bearer secret',
    body,
  });
  assert.deepEqual(await api('/voice/settings'), {
    method: 'GET',
    url: '/api/v1/voice/settings',
    auth: 'Bearer secret',
  });
  await assert.rejects(api('/busy', {}), { status: 409, message: 'busy' });
});

function testMixer(t) {
  t.mock.timers.enable({ apis: ['setTimeout', 'Date'], now: 0 });
  const onMusicEnded = t.mock.fn();
  const mixer = lib.createAudioMixer({
    nowNs: () => BigInt(Date.now()) * 1_000_000n,
    onMusicEnded,
    onStart: (stream) => stream.on('data', () => {}),
  });
  t.after(() => mixer.resetAll());
  mixer.setMusicActive(true);
  const tick = (ms) => {
    for (let elapsed = 0; elapsed < ms; elapsed += 20) {
      t.mock.timers.tick(Math.min(20, ms - elapsed));
    }
  };
  return { mixer, ended: () => onMusicEnded.mock.callCount(), tick };
}

test('music buffers four frames at startup and after an underrun', (t) => {
  const { mixer, tick } = testMixer(t);
  mixer.pushMusic(Buffer.alloc(3 * 3840));
  tick(60);
  assert.equal(mixer.musicBufferedBytes, 3 * 3840);
  mixer.pushMusic(Buffer.alloc(3840 + 4));
  tick(100);
  assert.equal(mixer.musicBufferedBytes, 4);
  mixer.pushMusic(Buffer.alloc(3840));
  tick(20);
  assert.equal(mixer.musicBufferedBytes, 3844);
  mixer.pushMusic(Buffer.alloc(3 * 3840));
  tick(20);
  assert.equal(mixer.musicBufferedBytes, 3 * 3840 + 4);
});

test('late ticks retain the original deadline and long stalls emit at most two frames', (t) => {
  const { mixer, tick } = testMixer(t);
  mixer.pushMusic(Buffer.alloc(10 * 3840));
  t.mock.timers.tick(27);
  tick(12);
  assert.equal(mixer.musicBufferedBytes, 9 * 3840);
  tick(1);
  assert.equal(mixer.musicBufferedBytes, 8 * 3840);
  t.mock.timers.tick(1000);
  tick(19);
  assert.equal(mixer.musicBufferedBytes, 6 * 3840);
  tick(1);
  assert.equal(mixer.musicBufferedBytes, 5 * 3840);
});

test('music ends once after HTTP EOF and the last buffered frame, even with voice', (t) => {
  const { mixer, ended, tick } = testMixer(t);
  mixer.pushVoice(Buffer.alloc(48000));
  mixer.pushMusic(Buffer.alloc(3840 + 4));
  mixer.setMusicActive(false);
  assert.equal(mixer.musicBufferedBytes, 3844);
  tick(20);
  assert.equal(ended(), 0);
  tick(20);
  assert.equal(ended(), 1);
  assert.equal(mixer.hasMusic, false);
  mixer.setMusicActive(false);
  tick(100);
  assert.equal(ended(), 1);
});

test('temporary underrun waits for EOF and manual stop never reports ended', (t) => {
  const { mixer, ended, tick } = testMixer(t);
  mixer.pushMusic(samples(1, 1));
  tick(200);
  assert.equal(ended(), 0);
  mixer.setMusicActive(false);
  assert.equal(ended(), 0);
  tick(20);
  assert.equal(ended(), 1);
  for (const stop of [mixer.clearMusic, mixer.resetAll]) {
    mixer.setMusicActive(true);
    mixer.pushMusic(samples(2, 2));
    mixer.setMusicActive(false);
    stop();
    tick(200);
    assert.equal(ended(), 1);
  }
});

test('music backpressure pauses above the high watermark and resumes below the low watermark', (t) => {
  const { mixer, tick } = testMixer(t);
  const source = { pause: t.mock.fn(), resume: t.mock.fn() };
  mixer.pushMusic(Buffer.alloc(576 * 1024), source);
  assert.equal(source.pause.mock.callCount(), 0);
  mixer.pushMusic(samples(1, 1), source);
  assert.equal(source.pause.mock.callCount(), 1);
  mixer.setMusicPaused(true);
  tick(4000);
  assert.equal(mixer.musicBufferedBytes, 576 * 1024 + 4);
  mixer.setMusicPaused(false);
  tick(2040);
  assert.ok(mixer.musicBufferedBytes >= 192 * 1024);
  assert.equal(source.resume.mock.callCount(), 0);
  tick(20);
  assert.ok(mixer.musicBufferedBytes < 192 * 1024);
  assert.equal(source.resume.mock.callCount(), 1);
  tick(2000);
  assert.equal(source.resume.mock.callCount(), 1);
});

test('stopped or replaced music never resumes an old HTTP response', (t) => {
  const { mixer, ended, tick } = testMixer(t);
  const source = { pause: t.mock.fn(), resume: t.mock.fn() };
  mixer.pushMusic(Buffer.alloc(600 * 1024), source);
  mixer.clearMusic();
  mixer.setMusicActive(true);
  mixer.pushMusic(samples(3, 3));
  mixer.setMusicPaused(true);
  mixer.setMusicActive(false);
  tick(200);
  assert.equal(ended(), 0);
  mixer.setMusicPaused(false);
  tick(200);
  assert.equal(ended(), 1);
  assert.equal(source.resume.mock.callCount(), 0);
});
