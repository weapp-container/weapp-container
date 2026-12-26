// The preview chrome owns all decoders. Only asset() may resolve a guest path;
// the media element never receives a network URL or a path into the host site.
const sessions = new WeakMap()
const legacy = new Map([
  ['wx.playBackgroundAudio', ['background', 'play']],
  ['wx.pauseBackgroundAudio', ['background', 'pause']],
  ['wx.stopBackgroundAudio', ['background', 'stop']],
  ['wx.seekBackgroundAudio', ['background', 'seek']],
  ['wx.getBackgroundAudioPlayerState', ['background', 'state']],
  ['wx.playVoice', ['voice', 'play']],
  ['wx.pauseVoice', ['voice', 'pause']],
  ['wx.stopVoice', ['voice', 'stop']],
])

function check(condition, message) {
  if (!condition) throw new Error(message)
}

function sessionFor(document) {
  let session = sessions.get(document)
  if (!session) {
    const view = document.defaultView
    check(typeof view?.Audio === 'function' && typeof view.URL?.createObjectURL === 'function', 'audio is unavailable')
    session = { view, owners: new Map(), mixWithOther: true }
    sessions.set(document, session)
  }
  return session
}

function newOwner(session, id) {
  const owner = {
    session, id, player: null, pendingPlay: null, tail: Promise.resolve(),
    generation: 0, intent: 0, revision: 0, sourceFailed: false,
    volume: 1, playbackRate: 1, loop: false, autoplay: false, startTime: 0,
  }
  session.owners.set(id, owner)
  return owner
}

function release(owner) {
  const player = owner.player
  if (!player) return
  owner.player = null
  player.listeners.abort()
  if (player.timer !== null) owner.session.view.clearTimeout(player.timer)
  try {
    player.audio.pause()
    player.audio.removeAttribute('src')
    player.audio.load()
  } finally {
    owner.session.view.URL.revokeObjectURL(player.url)
  }
}

function retire(owner) {
  owner.session.owners.delete(owner.id)
  owner.generation++
  release(owner)
}

export function retirePreviewAudio(document) {
  const session = sessions.get(document)
  if (!session) return
  sessions.delete(document)
  for (const owner of session.owners.values()) retire(owner)
}

function snapshot(audio) {
  const ranges = audio.buffered
  let buffered = 0
  for (let index = 0; index < ranges.length; index++) {
    if (ranges.start(index) <= audio.currentTime && ranges.end(index) >= audio.currentTime) {
      buffered = ranges.end(index)
      break
    }
  }
  return {
    currentTime: audio.currentTime, duration: Number.isFinite(audio.duration) ? audio.duration : 0,
    paused: audio.paused, buffered,
  }
}

function state(owner) {
  const player = owner.player
  if (!player?.started || player.stopped || player.audio.ended || player.audio.error) return { status: 2 }
  const { currentTime, duration, paused, buffered } = snapshot(player.audio)
  return {
    status: paused ? 0 : 1, dataUrl: player.src, currentPosition: currentTime, duration,
    downloadPercent: duration > 0 ? Math.min(100, Math.floor(100 * buffered / duration)) : 0,
  }
}

function notify(owner, emit, event, error) {
  if (owner.id === 'voice') return
  const audio = owner.player?.audio
  emit('audio', {
    contextId: owner.id, revision: owner.revision, event,
    ...(audio ? snapshot(audio) : { paused: true, currentTime: 0, duration: 0, buffered: 0 }),
    ...error,
  })
}

function mediaFailure(owner, emit) {
  const player = owner.player
  if (player.failed) return
  player.failed = true
  const code = player.audio.error?.code
  const errCode = code === 2 ? 10002 : code === 3 ? 10003 : code === 4 ? 10004 : 10001
  notify(owner, emit, 'Error', { errCode, errMsg: 'audio playback failed' })
}

// Use played media time, not elapsed wall time: buffering and pause must not
// consume a voice clip's requested duration.
function voiceTimer(owner, player) {
  const { view } = owner.session
  if (player.timer !== null) view.clearTimeout(player.timer)
  player.timer = null
  if (!player.limit || player.audio.paused || player.waiting) return
  const remaining = player.limit - player.audio.currentTime
  if (remaining <= 0) {
    release(owner)
    return
  }
  player.timer = view.setTimeout(() => {
    if (owner.player === player) voiceTimer(owner, player)
  }, Math.min(2147483647, Math.max(10, remaining * 1000)))
}

function observe(owner, player, emit) {
  const { audio } = player
  const on = (name, callback) => audio.addEventListener(name, () => {
    if (owner.player === player) callback()
  }, { signal: player.listeners.signal })
  const send = event => notify(owner, emit, event)
  on('error', () => mediaFailure(owner, emit))
  on('loadedmetadata', () => {
    if (!player.positioned && owner.startTime) audio.currentTime = owner.startTime
    send('State')
  })
  on('playing', () => {
    if (audio.paused || audio.ended) return
    player.waiting = false
    if (owner.id === 'voice') voiceTimer(owner, player)
    if (player.playing) return
    player.started = player.playing = true
    player.stopped = false
    // Preview focus applies only to audio in this session, never host apps.
    if (!owner.session.mixWithOther) {
      for (const other of owner.session.owners.values()) {
        if (other !== owner && other.player && !other.player.audio.paused) other.player.audio.pause()
      }
    }
    send('Play')
  })
  on('pause', () => {
    if (owner.id === 'voice') voiceTimer(owner, player)
    if (!player.playing || player.stopped || audio.ended) return
    player.playing = false
    send('Pause')
  })
  on('ended', () => {
    player.playing = false
    if (owner.id === 'voice') release(owner)
    else send('Ended')
  })
  on('waiting', () => {
    player.waiting = true
    if (owner.id === 'voice') voiceTimer(owner, player)
    else send('Waiting')
  })
  if (owner.id === 'voice') return
  for (const [name, event] of [
    ['durationchange', 'State'], ['progress', 'State'], ['canplay', 'Canplay'],
    ['timeupdate', 'TimeUpdate'], ['seeking', 'Seeking'], ['seeked', 'Seeked'],
  ]) on(name, () => send(event))
}

function attach(owner, blob, src, emit) {
  const { view } = owner.session
  const audio = new view.Audio()
  audio.preload = 'auto'
  audio.loop = owner.loop
  audio.volume = owner.volume
  audio.defaultPlaybackRate = audio.playbackRate = owner.playbackRate
  const player = {
    audio, src, listeners: new view.AbortController(), url: view.URL.createObjectURL(blob),
    playing: false, started: false, stopped: false, positioned: false, failed: false,
    waiting: false, timer: null, limit: 0,
  }
  owner.player = player
  try {
    observe(owner, player, emit)
    audio.src = player.url
  } catch (error) {
    release(owner)
    throw error
  }
}

function validateCommand(options) {
  const { api, contextId, command, value, position, duration, revision } = options
  const inner = typeof contextId === 'string' && /^audio-[1-9]\d{0,15}$/.test(contextId)
  const direct = legacy.get(api)
  if (direct) {
    check(contextId === direct[0] && command === direct[1], 'invalid audio operation')
  } else if (command === 'create') {
    check(inner && api === 'wx.createInnerAudioContext', 'invalid audio context')
  } else {
    check(inner || contextId === 'background', 'invalid audio context')
    const prefix = inner ? 'object:InnerAudioContext.' : 'object:BackgroundAudioManager.'
    check(typeof command === 'string' && api === prefix + command, 'invalid audio operation')
    check(['src', 'startTime', 'playbackRate', 'play', 'pause', 'stop', 'seek'].includes(command) ||
      (inner && ['volume', 'autoplay', 'loop', 'destroy'].includes(command)), 'unsupported audio operation')
  }
  if (command === 'src' || (command === 'play' && direct)) {
    check(typeof value === 'string' && (!direct || value.trim()), 'audio source is required')
    if (contextId === 'voice') {
      check(!/^(?!wxfile:\/\/)(?:[a-z][\w+.-]*:|\/\/)/i.test(value.trim()), 'voice requires a local file')
      check(duration === undefined || (Number.isFinite(duration) && duration > 0), 'invalid voice duration')
    } else {
      check(Number.isSafeInteger(revision) && revision > 0, 'invalid audio source revision')
    }
    return true
  }
  if (command === 'seek') check(Number.isFinite(position) && position >= 0, 'invalid seek position')
  if (command === 'startTime') check(Number.isFinite(value) && value >= 0, 'invalid startTime')
  if (command === 'volume') check(Number.isFinite(value) && value >= 0 && value <= 1, 'invalid volume')
  if (command === 'playbackRate') check(Number.isFinite(value) && value >= 0.5 && value <= 2, 'invalid playbackRate')
  if (command === 'autoplay' || command === 'loop') check(typeof value === 'boolean', 'expected a boolean')
  return false
}

function configure(owner, command, value) {
  const audio = owner.player?.audio
  if (audio) {
    if (command === 'volume') audio.volume = value
    if (command === 'loop') audio.loop = value
    if (command === 'playbackRate') audio.defaultPlaybackRate = audio.playbackRate = value
    if (command === 'startTime' && !owner.player.started && audio.readyState > 0) audio.currentTime = value
  }
  owner[command] = value
}

async function execute(ctx, owner, source, generation, intent) {
  const { signal, options, emit } = ctx
  const { command, value } = options
  const current = () => owner.session.owners.get(owner.id) === owner && generation === owner.generation && !signal.aborted
  check(!signal.aborted && owner.session.owners.get(owner.id) === owner, 'audio context retired')
  const setting = ['volume', 'playbackRate', 'startTime', 'loop', 'autoplay'].includes(command)
  if (setting) {
    configure(owner, command, value)
    if (command !== 'autoplay' || !value || !owner.player) return {}
  }
  check(current(), 'audio source superseded')
  if (command === 'state') return state(owner)
  const cancel = () => {
    if (generation === owner.generation) release(owner)
  }
  signal.addEventListener('abort', cancel, { once: true })
  let errorCode = 10001
  try {
    if (source && !owner.player) {
      if (!value) return {}
      errorCode = /^https?:\/\//i.test(value) ? 10002 : 10003
      let blob
      try {
        blob = await ctx.asset(value)
      } catch (cause) {
        throw new Error('unable to load audio source', { cause })
      }
      check(current(), 'audio source superseded')
      // Native HLS can follow playlist URLs outside the verified asset path,
      // even if a packaged file was handed to us without a playlist MIME type.
      check(!/mpegurl/i.test(blob.type) && !/^\s*#EXTM3U/i.test(await blob.slice(0, 32).text()), 'audio playlists are not supported')
      check(current(), 'audio source superseded')
      attach(owner, blob, value, emit)
      errorCode = 10001
      if (command === 'src' && owner.id !== 'background' && !owner.autoplay) return {}
    }
    const player = owner.player
    check(player, 'audio source is not set')
    const { audio } = player
    if (command === 'seek') {
      player.positioned = true
      audio.currentTime = options.position
    } else if (command === 'pause') {
      audio.pause()
    } else if (command === 'stop') {
      if (owner.id === 'voice') release(owner)
      else {
        player.stopped = player.positioned = true
        player.playing = false
        audio.pause()
        audio.currentTime = 0
        notify(owner, emit, 'Stop')
      }
    } else {
      check(intent === owner.intent, 'audio playback interrupted')
      if (owner.id === 'voice' && options.duration !== undefined) player.limit = audio.currentTime + options.duration
      owner.pendingPlay = player
      try {
        await audio.play()
      } catch (cause) {
        const reason = cause.name === 'NotAllowedError' ? 'browser blocked audio playback' : 'audio playback failed'
        throw new Error(reason, { cause })
      } finally {
        owner.pendingPlay = null
      }
      check(current() && intent === owner.intent && owner.player === player, 'audio playback interrupted')
    }
    return {}
  } catch (error) {
    // An immediately queued play() must still reject if its src load failed,
    // but the single failed acquisition produces only one error notification.
    if (current() && !owner.sourceFailed && !owner.player?.failed && (errorCode !== 10001 || intent === owner.intent)) {
      if (source && !owner.player) owner.sourceFailed = true
      if (owner.player?.audio.error) mediaFailure(owner, emit)
      else notify(owner, emit, 'Error', { errCode: errorCode, errMsg: error.message || 'audio operation failed' })
    }
    throw error
  } finally {
    signal.removeEventListener('abort', cancel)
  }
}

export async function previewAudio(ctx) {
  const { name, options, signal, document } = ctx
  check(name === 'wx.innerAudioContext' && !signal.aborted, 'invalid audio request')
  const { contextId, command, value } = options
  const session = sessionFor(document)
  if (options.api === 'wx.setInnerAudioOption') {
    check(command === 'configure' && contextId === 'inner' && typeof options.mixWithOther === 'boolean', 'invalid audio option')
    check(options.speakerOn === undefined && options.obeyMuteSwitch === undefined, 'device audio routing is unavailable')
    session.mixWithOther = options.mixWithOther
    return {}
  }
  const source = validateCommand(options)
  let owner = session.owners.get(contextId)
  if (command === 'create') {
    check(!owner, 'duplicate audio context')
    const singles = Number(session.owners.has('background')) + Number(session.owners.has('voice'))
    check(session.owners.size - singles < 8, 'audio context limit exceeded')
    newOwner(session, contextId)
    return {}
  }
  if (!owner && (contextId === 'background' || contextId === 'voice')) owner = newOwner(session, contextId)
  check(owner, 'unknown audio context')
  if (command === 'destroy') {
    retire(owner)
    return {}
  }
  // Queue by context, not by document. Revoke an old source synchronously so
  // an outstanding asset read or play promise cannot start it after replacement.
  if (source) {
    const player = owner.player
    const resume = command === 'play' && player?.src === value && player.started &&
      player.audio.paused && !player.stopped && !player.audio.ended && !player.failed
    if (!resume) {
      owner.generation++
      owner.intent++
      owner.sourceFailed = false
      release(owner)
    }
    owner.revision = options.revision || 0
  } else if (command === 'pause' || command === 'stop') {
    owner.intent++
    owner.pendingPlay?.audio.pause()
  }
  const { generation, intent } = owner
  const result = owner.tail.then(() => execute(ctx, owner, source, generation, intent))
  // A failed command rejects its own RPC but must not poison the next one.
  owner.tail = result.then(() => undefined, () => undefined)
  return result
}
