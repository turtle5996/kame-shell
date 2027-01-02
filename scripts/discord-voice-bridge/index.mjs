// Connects one Discord voice channel to the AI of one kame-shell node: what
// people say is transcribed and sent to the AI, and its reply is read out.
//
// kame-core starts it and reads its stdout, which has one JSON object per line:
//   {"event":"ready"} {"event":"reconnecting"} {"event":"error","message":"..."}
// It leaves the channel on SIGTERM and SIGINT, and with BRIDGE_STDIN=1 also when
// its stdin is closed, which works on every platform and if kame-core crashes.

import { once } from 'node:events';
import http from 'node:http';
import https from 'node:https';
import { Readable } from 'node:stream';
import { setTimeout as sleep } from 'node:timers/promises';
import {
  AudioPlayerStatus,
  EndBehaviorType,
  StreamType,
  VoiceConnectionStatus,
  createAudioPlayer,
  createAudioResource,
  entersState,
  joinVoiceChannel,
} from '@discordjs/voice';
import { Client, Events, GatewayIntentBits } from 'discord.js';
import prism from 'prism-media';
import {
  SPEECH_RATE,
  createAudioMixer,
  createSpeechAgc,
  encodeWav,
  kameApi,
  liveRetryDelay,
  liveWsUrl,
  musicStreamUrl,
  pcmFrames,
  pcmMillis,
  splitText,
  toSpeechPcm,
  upsample24kMonoTo48kStereo,
  wavToDiscordPcm,
} from './lib.mjs';

/** A pause this long ends what somebody says in turn-based mode. */
const SILENCE_MS = 550;
/** Longer pause in live mode so breathing/mid-sentence pauses do not prematurely end a turn. */
const LIVE_SILENCE_MS = 1400;
/** Tolerance for jitter gaps between live audio chunks (50 * 20ms = 1s) before going Idle. */
const LIVE_MAX_MISSED_FRAMES = 50;
/** Anything shorter is a cough or a click. */
const MIN_SPEECH_MS = 300;
/** Fits kame-core's limit for requests. */
const MAX_SPEECH_MS = 90_000;
const CONNECT_MS = 20_000;
const RECONNECT_MS = 5_000;
/** Gemini may have to be tried with several keys and models. */
const LIVE_READY_MS = 45_000;
/** A live session that lasted this long was not part of a series of failures. */
const LIVE_STABLE_MS = 60_000;
/** One failure is mostly over before anybody notices. */
const LIVE_NOTICE_AFTER = 2;
/** How long to wait while the chat is busy with a message from elsewhere. */
const BUSY_MS = 5 * 60_000;
/** Discord allows 2000. */
const MAX_MESSAGE_CHARS = 1950;
/** Of one reply. The rest can be read in the text channel. */
const MAX_SPOKEN_CHARS = 1500;
const CODE_NOTICE = '코드는 화면을 확인하세요.';

const env = (name) => {
  const value = process.env[name]?.trim();
  if (!value) fail(`${name} is not set`);
  return value;
};

const emit = (event, extra = {}) =>
  process.stdout.write(`${JSON.stringify({ event, ...extra })}\n`);
const log = (what, error) => process.stderr.write(`${what}: ${error?.message ?? error}\n`);

function fail(message) {
  emit('error', { message });
  process.exit(1);
}

const TOKEN = env('DISCORD_BOT_TOKEN');
const GUILD_ID = env('GUILD_ID');
const VOICE_CHANNEL_ID = env('VOICE_CHANNEL_ID');
// Voice channels have a text chat of their own.
const TEXT_CHANNEL_ID = process.env.TEXT_CHANNEL_ID?.trim() || VOICE_CHANNEL_ID;
const NODE_ID = env('NODE_ID');
const KAME_URL = env('KAME_URL');
const KAME_TOKEN = env('KAME_TOKEN');
const api = kameApi(KAME_URL, KAME_TOKEN);
const LIVE_CHUNK_ALIGN = 12;

const client = new Client({
  intents: [GatewayIntentBits.Guilds, GatewayIntentBits.GuildVoiceStates],
  // What an AI writes must not be able to ping anybody.
  allowedMentions: { parse: [] },
});
const player = createAudioPlayer({
  behaviors: { maxMissedFrames: LIVE_MAX_MISSED_FRAMES },
});
let connection = null;
let textChannel = null;
let sessionId = process.env.SESSION_ID?.trim() || null;
let leaving = false;
let liveMode = false;
let liveWs = null;
let musicRequest = null;
let currentTrackId = null;
const mixer = createAudioMixer({
  onMusicEnded() {
    const trackId = currentTrackId;
    currentTrackId = null;
    if (trackId && !leaving && liveWs?.readyState === WebSocket.OPEN) {
      liveWs.send(JSON.stringify({ type: 'music', action: 'ended', track_id: trackId }));
    }
  },
  onStart: (stream) => {
    if (leaving) {
      stream.destroy();
      return;
    }
    player.play(createAudioResource(stream, { inputType: StreamType.Raw }));
  },
});

function stopMusicStream() {
  currentTrackId = null;
  if (musicRequest) {
    try {
      musicRequest.destroy();
    } catch {
      // Already destroyed.
    }
    musicRequest = null;
  }
  mixer.clearMusic();
}

function handleMusicEvent(msg) {
  switch (msg.action) {
    case 'play': {
      stopMusicStream();
      if (!msg.track_id || leaving) return;
      const url = new URL(musicStreamUrl(KAME_URL, KAME_TOKEN, msg.track_id, 'pcm'));
      const transport = url.protocol === 'https:' ? https : http;
      currentTrackId = msg.track_id;
      mixer.setMusicActive(true);
      const req = transport.get(url, (res) => {
        if (leaving || musicRequest !== req) {
          res.destroy();
          return;
        }
        if (res.statusCode !== 200) {
          log('music stream failed', `status ${res.statusCode}`);
          res.resume();
          if (musicRequest === req) stopMusicStream();
          return;
        }
        let carry = Buffer.alloc(0);
        res.on('data', (chunk) => {
          if (leaving || musicRequest !== req) return;
          const combined = carry.length > 0 ? Buffer.concat([carry, chunk]) : chunk;
          const usable = combined.length - (combined.length % 4);
          carry = combined.subarray(usable);
          if (usable > 0) mixer.pushMusic(combined.subarray(0, usable), res);
        });
        res.on('end', () => {
          if (musicRequest === req) {
            musicRequest = null;
            mixer.setMusicActive(false);
          }
        });
        res.once('error', (error) => {
          log('music stream error', error);
          if (musicRequest === req) stopMusicStream();
        });
        res.once('close', () => {
          if (musicRequest === req) stopMusicStream();
        });
      });
      req.on('error', (error) => {
        log('music request error', error);
        if (musicRequest === req) stopMusicStream();
      });
      musicRequest = req;
      break;
    }
    case 'pause':
      mixer.setMusicPaused(true);
      break;
    case 'resume':
      mixer.setMusicPaused(false);
      break;
    case 'stop':
      stopMusicStream();
      break;
    case 'volume':
      if (typeof msg.volume === 'number' && Number.isFinite(msg.volume)) {
        mixer.setMusicVolume(msg.volume);
      }
      break;
  }
}

// ---- leaving ----

async function leave(code = 0) {
  if (leaving) return;
  leaving = true;
  clearTimeout(liveRetry);
  stopMusicStream();
  mixer.resetAll();
  interrupt();
  if (liveWs) {
    try {
      liveWs.close();
    } catch {
      // Closing already.
    }
    liveWs = null;
  }
  if (connection && connection.state.status !== VoiceConnectionStatus.Destroyed) {
    connection.destroy();
    // Lets the goodbye reach Discord; otherwise the bot stays visible for a while.
    await sleep(300);
  }
  await Promise.race([client.destroy(), sleep(2000)]).catch(() => {});
  process.exit(code);
}

async function giveUp(message) {
  if (leaving) return;
  emit('error', { message });
  await leave(1);
}

process.on('SIGTERM', () => leave());
process.on('SIGINT', () => leave());
if (process.env.BRIDGE_STDIN === '1') {
  process.stdin.on('end', () => leave());
  process.stdin.on('error', () => leave());
  process.stdin.resume();
}

// ---- listening ----

/** The users whose speech is being recorded. */
const recording = new Set();
/** Recordings that are not answered yet, apart from the one being worked on. */
let waiting = 0;
let work = Promise.resolve();

function onSpeech(userId) {
  // Other bots, such as those that play music.
  if (leaving || client.users.cache.get(userId)?.bot) return;
  const isLive = liveMode && liveWs?.readyState === WebSocket.OPEN;
  // Turn-based mode uses local barge-in; live mode lets the upstream VAD decide `interrupted`.
  if (!isLive) interrupt();
  if (recording.has(userId)) return;
  recording.add(userId);

  const stream = connection.receiver.subscribe(userId, {
    end: { behavior: EndBehaviorType.AfterSilence, duration: isLive ? LIVE_SILENCE_MS : SILENCE_MS },
  });
  const decoder = new prism.opus.Decoder({ rate: 48_000, channels: 2, frameSize: 960 });
  if (isLive) {
    let carry = Buffer.alloc(0);
    const agc = createSpeechAgc(SPEECH_RATE);
    const sendChunk = (pcm) => {
      if (leaving || liveWs?.readyState !== WebSocket.OPEN) return;
      const combined = carry.length > 0 ? Buffer.concat([carry, pcm]) : pcm;
      const usable = combined.length - (combined.length % LIVE_CHUNK_ALIGN);
      carry = combined.subarray(usable);
      if (usable === 0) return;
      const speechPcm = toSpeechPcm(combined.subarray(0, usable), { agc });
      if (speechPcm.length === 0) return;
      liveWs.send(JSON.stringify({ type: 'audio', data: speechPcm.toString('base64') }));
    };
    decoder.on('data', sendChunk);
    decoder.on('error', (error) => {
      log('cannot decode audio', error);
      stream.destroy();
    });
    stream.on('error', (error) => log('cannot receive audio', error));
    stream.on('data', (packet) => {
      if (!decoder.destroyed) decoder.write(packet);
    });
    stream.once('close', () => {
      let done = false;
      const finish = () => {
        if (done) return;
        done = true;
        recording.delete(userId);
        decoder.destroy();
        // Do not send end_turn here: Gemini Live's server VAD already detects
        // turn boundaries, and manual audioStreamEnd cuts off pauses mid-sentence.
      };
      decoder.once('end', finish);
      decoder.once('close', finish);
      if (decoder.destroyed) finish();
      else decoder.end();
    });
    return;
  }

  const chunks = [];
  let length = 0;
  decoder.on('data', (pcm) => {
    chunks.push(pcm);
    length += pcm.length;
    if (pcmMillis(length) >= MAX_SPEECH_MS) stream.destroy();
  });
  // A packet that is broken ends the recording, but what came before counts.
  decoder.on('error', (error) => {
    log('cannot decode audio', error);
    stream.destroy();
  });
  stream.on('error', (error) => log('cannot receive audio', error));
  stream.on('data', (packet) => {
    if (!decoder.destroyed) decoder.write(packet);
  });
  stream.once('close', () => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      recording.delete(userId);
      decoder.destroy();
      if (!leaving && pcmMillis(length) >= MIN_SPEECH_MS) enqueue(userId, Buffer.concat(chunks));
    };
    decoder.once('end', finish);
    decoder.once('close', finish);
    if (decoder.destroyed) finish();
    else decoder.end();
  });
}

/** One after the other, as they share a chat. */
function enqueue(userId, pcm) {
  waiting += 1;
  work = work.then(async () => {
    waiting -= 1;
    try {
      await answer(userId, pcm);
    } catch (error) {
      log('cannot answer', error);
      await post(`⚠️ ${error.message}`);
    }
  });
}

// ---- answering ----

async function answer(userId, pcm) {
  const user = await client.users.fetch(userId);
  if (user.bot || leaving) return;
  const wav = encodeWav(toSpeechPcm(pcm), SPEECH_RATE);
  const { text: heard } = await api('/voice/transcribe', {
    audio_base64: wav.toString('base64'),
    mime_type: 'audio/wav',
  });
  const text = heard?.trim();
  if (!text) return;
  await post(`🎙️ **${user.displayName}**: ${text}`);
  const typing = setInterval(() => textChannel.sendTyping().catch(() => {}), 8000);
  textChannel.sendTyping().catch(() => {});
  let reply;
  try {
    reply = await ask(text);
  } finally {
    clearInterval(typing);
  }
  if (!reply.trim()) {
    await post('⚠️ The AI ended without an answer.');
    return;
  }
  await post(reply);
  await speak(reply);
}

async function ask(text) {
  sessionId ??= await createSession();
  const giveUpAt = Date.now() + BUSY_MS;
  for (;;) {
    try {
      // The mark also keeps the text from being taken for a slash command.
      const body = { content: `[음성 대화] ${text}`, attachments: [] };
      const reply = await api(`/sessions/${sessionId}/messages`, body);
      return reply.assistant_message.content;
    } catch (error) {
      // Somebody is writing to the AI in the text channel.
      if (error.status !== 409 || Date.now() > giveUpAt || leaving) throw error;
      await sleep(1500);
    }
  }
}

/** Only when it is started by hand; kame-core names the chat of the text channel. */
async function createSession() {
  const profile = env('AI_PROFILE_ID');
  const body = { ai_profile_id: profile, node_id: NODE_ID, source: 'discord' };
  return (await api('/sessions', body)).id;
}

async function post(text) {
  for (const part of splitText(text, MAX_MESSAGE_CHARS)) {
    try {
      await textChannel.send(part);
    } catch (error) {
      log('cannot post to the text channel', error);
      return;
    }
  }
}

/** Aborts the reply that is being read out, once its first sentence plays. */
let speech = null;

/** Silences the bot, and drops the sentences that it was still to say. */
function interrupt() {
  speech?.abort();
  stopLivePlayback();
  if (!mixer.hasMusic) player.stop(true);
}

// ---- live voice ----

async function detectLiveVoice() {
  const override = process.env.LIVE_VOICE?.trim();
  if (override === '1') return true;
  if (override === '0') return false;
  try {
    const settings = await api('/voice/settings');
    return Boolean(settings?.live_backend && settings.live_backend !== 'off');
  } catch (error) {
    log('cannot read voice settings', error);
    return false;
  }
}

function stopLivePlayback() {
  mixer.resetVoice();
}

function playLiveAudio(base64) {
  if (!base64 || leaving) return;
  const pcm48k = upsample24kMonoTo48kStereo(Buffer.from(base64, 'base64'));
  if (pcm48k.length === 0) return;
  mixer.pushVoice(pcm48k);
}

async function onLiveMessage(raw) {
  let msg;
  try {
    msg = JSON.parse(typeof raw === 'string' ? raw : raw.toString('utf8'));
  } catch (error) {
    log('invalid live voice message', error);
    return;
  }
  switch (msg.type) {
    case 'ready':
      break;
    case 'audio':
      playLiveAudio(msg.data);
      break;
    case 'music':
      handleMusicEvent(msg);
      break;
    case 'transcript':
      // Live call transcripts are saved in kame-shell's live call history; don't spam Discord text chat.
      break;
    case 'interrupted':
      interrupt();
      break;
    case 'ended':
      await leave(0);
      break;
    case 'error':
      liveError = msg.message ?? null;
      log('live voice error', msg.message ?? 'unknown error');
      break;
  }
}

/** What the server said last about why live voice does not work. */
let liveError = null;
let liveFailures = 0;
let liveRetry = null;

/**
 * Connects to live voice. Until that is ready, and while it is away, people are
 * answered turn by turn.
 */
function startLiveVoice() {
  const ws = new WebSocket(liveWsUrl(KAME_URL, KAME_TOKEN));
  let readyAt = 0;
  const timer = setTimeout(() => ws.close(), LIVE_READY_MS);
  ws.addEventListener('message', ({ data }) => {
    // It opens before the server has reached Gemini.
    if (!readyAt && !leaving && JSON.parse(data).type === 'ready') {
      readyAt = Date.now();
      // A turn-based reply would be mixed with what live voice says.
      interrupt();
      liveWs = ws;
      liveMode = true;
      if (liveFailures > 0) log('live voice', 'connected again');
      liveError = null;
      clearTimeout(timer);
    }
    onLiveMessage(data).catch((error) => log('live voice message failed', error));
  });
  ws.addEventListener('error', (event) => {
    log('live voice websocket', event.error ?? 'error');
  });
  ws.addEventListener('close', (event) => {
    if (liveWs === ws) {
      liveWs = null;
      liveMode = false;
      stopMusicStream();
      stopLivePlayback();
    }
    clearTimeout(timer);
    if (leaving) return;
    if (readyAt && Date.now() - readyAt >= LIVE_STABLE_MS) liveFailures = 0;
    retryLiveVoice(`code ${event.code}`);
  });
}

/** Sessions end by themselves after a while, and quotas are refilled. */
function retryLiveVoice(reason) {
  const delay = liveRetryDelay(liveFailures);
  liveFailures += 1;
  log('live voice closed', `${reason}, trying again in ${delay / 1000} s`);
  if (liveFailures === LIVE_NOTICE_AFTER) {
    const why = liveError ? `: ${liveError}` : '.';
    post(`⚠️ Gemini Live에 연결하지 못해 일반 음성 대화로 답합니다. 계속 다시 연결합니다${why}`);
  }
  clearTimeout(liveRetry);
  liveRetry = setTimeout(() => {
    if (!leaving) startLiveVoice();
  }, delay);
}

/** What is to be said of a reply in Markdown, sentence by sentence and without code. */
function sentencesOf(reply) {
  const sentences = [];
  let length = 0;
  const add = (text) => {
    // Nothing is left to say of rules, bare addresses and the like.
    if (!/[\p{L}\p{N}]/u.test(text.replace(/https?:\/\/\S+/g, ''))) return;
    if (length >= MAX_SPOKEN_CHARS) return;
    length += text.length;
    sentences.push(text.trim());
  };
  let fence = null;
  for (const line of reply.split(/\r?\n/)) {
    const bare = line.trim();
    if (fence) {
      if (bare.length >= fence.length && bare === fence[0].repeat(bare.length)) fence = null;
      continue;
    }
    // ```x``` within a line, and then the start of a block.
    const parts = line.split(/(`{3,}).*?\1`*/).filter((part) => !/^`{3,}$/.test(part));
    parts.forEach((part, i) => {
      if (i > 0) add(CODE_NOTICE);
      const open = /`{3,}|^\s*~{3,}/.exec(part);
      const prose = open ? part.slice(0, open.index) : part;
      // Not after the number of a list item.
      prose.split(/(?<=[.!?…][)\]"'”’*_`]*)(?<!^\s*\d+\.)\s+|(?<=[。！？])/).forEach(add);
      if (!open) return;
      add(CODE_NOTICE);
      fence = open[0].trim();
    });
  }
  return sentences;
}

/** Reads the reply out, unless somebody has said something new. */
async function speak(reply) {
  // Live voice may have come back, which would talk over it.
  if (waiting > 0 || leaving || liveMode) return;
  const sentences = sentencesOf(reply);
  const abort = new AbortController();
  const { signal } = abort;
  const fetched = [];
  const fetchAudio = (i) => {
    if (i >= sentences.length) return null;
    if (!fetched[i]) {
      fetched[i] = api('/voice/speak', { text: sentences[i] }, signal);
      // Reported when it is its turn.
      fetched[i].catch(() => {});
    }
    return fetched[i];
  };
  try {
    for (let i = 0; i < sentences.length; i++) {
      const current = fetchAudio(i);
      // The next one is ready by the time that this one has been said.
      fetchAudio(i + 1);
      const { audio_base64: audio } = await current;
      if (signal.aborted) return;
      fetched[i] = null;
      if (!audio) continue;
      if (!speech) {
        while (recording.size > 0 && !leaving) await sleep(100);
        if (waiting > 0 || leaving) return;
        speech = abort;
      }
      const ended = once(player, AudioPlayerStatus.Idle, { signal });
      ended.catch(() => {});
      player.play(resourceOf(Buffer.from(audio, 'base64')));
      await ended;
    }
  } catch (error) {
    if (!signal.aborted) throw error;
  } finally {
    speech = null;
    abort.abort();
  }
}

function resourceOf(bytes) {
  const pcm = wavToDiscordPcm(bytes);
  try {
    return pcm
      ? createAudioResource(Readable.from(pcmFrames(pcm), { objectMode: false }), {
          inputType: StreamType.Raw,
        })
      : // MP3 and others are converted by ffmpeg.
        createAudioResource(Readable.from([bytes], { objectMode: false }), {
          inputType: StreamType.Arbitrary,
        });
  } catch (error) {
    throw new Error(
      `The reply cannot be played (${error.message}). ` +
        'Install ffmpeg, or choose a voice of this computer in the settings.',
    );
  }
}

player.on('error', (error) => {
  stopLivePlayback();
  log('cannot play audio', error);
});
player.on(AudioPlayerStatus.Idle, () => {
  stopLivePlayback();
});
player.on(AudioPlayerStatus.Playing, () => {
  // Somebody may have started to speak while the audio was being prepared (turn-based mode only).
  if (!liveMode && recording.size > 0) interrupt();
});

// ---- connecting ----

async function join() {
  const guild = await client.guilds.fetch(GUILD_ID).catch(() => null);
  if (!guild) throw new Error('The bot is not a member of that Discord server.');
  const channel = await client.channels.fetch(VOICE_CHANNEL_ID).catch(() => null);
  if (!channel?.isVoiceBased() || channel.guildId !== GUILD_ID) {
    throw new Error('The bot cannot see a voice channel with that ID in the Discord server.');
  }
  if (!channel.joinable) throw new Error(`The bot has no permission to join ${channel.name}.`);
  textChannel = await client.channels.fetch(TEXT_CHANNEL_ID).catch(() => null);
  if (!textChannel?.isSendable()) throw new Error('The bot cannot write to the text channel.');

  connection = joinVoiceChannel({
    guildId: GUILD_ID,
    channelId: VOICE_CHANNEL_ID,
    adapterCreator: guild.voiceAdapterCreator,
    selfDeaf: false,
    selfMute: false,
  });
  connection.on('error', (error) => log('voice connection', error));
  try {
    await entersState(connection, VoiceConnectionStatus.Ready, CONNECT_MS);
  } catch {
    throw new Error('The voice channel did not answer in time.');
  }
  connection.subscribe(player);
  connection.on(VoiceConnectionStatus.Disconnected, reconnect);
  connection.receiver.speaking.on('start', onSpeech);
}

let reconnecting = false;
async function reconnect() {
  if (reconnecting || leaving) return;
  reconnecting = true;
  emit('reconnecting');
  try {
    // It does so by itself, unless the bot was removed from the channel.
    await Promise.race([
      entersState(connection, VoiceConnectionStatus.Signalling, RECONNECT_MS),
      entersState(connection, VoiceConnectionStatus.Connecting, RECONNECT_MS),
    ]);
    await entersState(connection, VoiceConnectionStatus.Ready, CONNECT_MS);
    emit('ready');
  } catch {
    await giveUp('The bot was disconnected from the voice channel.');
  } finally {
    reconnecting = false;
  }
}

process.on('unhandledRejection', (error) => log('unhandled', error));
client.on(Events.Error, (error) => log('Discord', error));
client.once(Events.ClientReady, async () => {
  try {
    await join();
    if (!leaving) emit('ready');
    // Takes a while, in which people are answered turn by turn.
    if (!leaving && (await detectLiveVoice())) startLiveVoice();
  } catch (error) {
    await giveUp(error.message);
  }
});

try {
  await client.login(TOKEN);
} catch (error) {
  // Discord's library never includes the token in its errors.
  await giveUp(`Discord refuses the bot: ${error.message}`);
}
