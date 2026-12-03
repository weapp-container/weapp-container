import { BrowserWavRecorder } from './browser-wav-recorder.mjs'
import { HOST_API_RESOURCE_MAX_BYTES } from './worker-session-client.mjs'

const MAX_BINARY_BYTES = 32 * 1024 * 1024
const id = prefix => `${prefix}-${globalThis.crypto.randomUUID()}`
const check = (value, message, code = 'invalid_request') => { if (!value) throw Object.assign(new Error(message), { code }) }
const ok = (name, result = {}) => ({ errMsg: `${name.replace(/^wx\./, '')}:ok`, ...result })
const parse = value => typeof value === 'string' ? JSON.parse(value) : value

export function installRecorder(host, support) {
    const env = host.env
    const deferred=()=>{let resolve,reject;const promise=new Promise((yes,no)=>{resolve=yes;reject=no});promise.catch(()=>{});return {promise,resolve,reject}}
    const now=()=>env.performance?.now?.() ?? Date.now()
    const mime=value=>String(value||'').split(';',1)[0].trim().toLowerCase()
    const retired=()=>Object.assign(new Error('recorder owner retired'),{code:'cancelled'})
    const current=record=>!host.closed&&!record.owner.disposed&&record.owner.generation===record.generation&&host.objects.get(record.objectId)?.value===record.owner
    const live=record=>current(record)&&!record.revoked
    const activeTime=record=>record.elapsed+(record.segment===null?0:Math.max(0,now()-record.segment))
    const clearTimer=record=>{if(record.timer!==null){env.clearTimeout(record.timer);record.timer=null}}
    const report=(record,error)=>{host.diagnostic(error);if(current(record))host.emit('Error',{errMsg:error?.message||String(error),...(error?.code===undefined?{}:{errCode:error.code})},record.objectId,{coalesce:false,isCurrent:()=>current(record)})}
    const rememberTracks=record=>{
      // Enumerate again on retry if getTracks itself failed. Every acquired
      // track gets one stable release action, including a late permission result.
      for(const track of record.stream?.getTracks()||[])if(!record.tracks.has(track)) {
        const ended=()=>{if(live(record)&&!record.stopObserved){emit(record,'InterruptionBegin',{});report(record,new Error('microphone track ended'));revoke(record)}}
        const item={stop:async()=>{if(track.readyState!=='ended')await track.stop();check(track.readyState==='ended','microphone track stop is not acknowledged')},detach:()=>track.removeEventListener('ended',ended)}
        record.tracks.set(track,item);track.addEventListener('ended',ended)
      }
    }
    const cleanTracks=async record=>{
      const errors=[];rememberTracks(record)
      for(const item of record.tracks.values())for(const action of [item.stop,item.detach])try{await host.release(action)}catch(error){errors.push(error)}
      if(errors.length)throw errors[0]
    }
    const stopNative=async record=>{
      await record.ready.promise
      if(!record.startIssued||record.stopObserved)return
      // stop() changes .state synchronously; only the real stop event proves
      // that final dataavailable and the native recording operation have ended.
      if(!record.stopRequested&&record.recorder.state!=='inactive'){record.recorder.stop();record.stopRequested=true;record.elapsed=activeTime(record);record.segment=null}
      await record.terminal.promise
    }
    const finalize=record=>{
      if(record.finalized)return Promise.resolve()
      if(record.finalizing)return record.finalizing
      const operation=(async()=>{
        await record.ready.promise
        if(record.startIssued)await record.terminal.promise
        await host.release(record.detachStartAbort)
        for(const intent of record.actionAborts.values())await host.release(intent.detach)
        await host.release(record.releaseRecorder)
        await cleanTracks(record);await host.release(record.clearTimer)
        if(record.recorder)await host.release(record.detach)
        if(live(record)&&record.startIssued) {
          check(record.chunks.length&&record.bytes>0,'native recorder produced no encoded audio')
          check(record.acceptedMimes.includes(mime(record.recorder.mimeType)),'native recorder changed the requested encoding','unsupported')
          const blob=new (env.Blob||Blob)(record.chunks,{type:record.recorder.mimeType})
          check(blob.size===record.bytes&&blob.size<=MAX_BINARY_BYTES,'native recording exceeded its complete-file bound')
          record.path||=`wxfile://user/tmp/${id('recording')}.${record.format}`
          if(!record.persisted){
            record.writeStarted=true
            try{await host.files.write(record.path,blob);record.persisted=true}
            catch(error){await host.release(record.removeFile);throw error}
          }
          if(live(record)) {
            const duration=record.backend==='wav-worklet'?record.recorder.recordedDurationMs:record.elapsed
            if(!emit(record,'Stop',{tempFilePath:record.path,fileSize:blob.size,duration:Math.round(duration),mimeType:blob.type,...(record.backend==='wav-worklet'?{sampleRate:record.sampleRate,numberOfChannels:record.channels,pcmBitsPerSample:16,pcmBitRate:record.recorder.audioBitsPerSecond}:{})}))record.revoked=true
            else record.published=true
          }
        }
        // A write already in progress at revocation must finish and then be
        // removed from the old private scope before this owner acknowledges drain.
        if(record.writeStarted&&!record.published)await host.release(record.removeFile)
        record.chunks=[];record.bytes=0;record.finalized=true;record.owner.records.delete(record)
        if(record.owner.current===record)record.owner.current=null
      })()
      record.finalizing=operation.finally(()=>{record.finalizing=null});record.finalizing.catch(()=>{});return record.finalizing
    }
    const revoke=record=>{
      record.revoked=true
      try{host.track(Promise.resolve(host.release(record.dispose))).catch(error=>report(record,error))}catch(error){report(record,error)}
    }
    const emit=(record,event,value)=>{
      const isCurrent=()=>event==='InterruptionBegin'?current(record):live(record)
      if(!isCurrent())return false
      const accepted=host.emit(event,value,record.objectId,{coalesce:false,isCurrent})
      if(!accepted)revoke(record)
      return accepted
    }
    const schedule=record=>{
      clearTimer(record)
      // PCM duration is measured and stopped on the native render thread.
      if(record.backend==='wav-worklet')return
      if(live(record)&&!record.stopRequested&&record.segment!==null)record.timer=env.setTimeout(()=>{
        record.timer=null
        if(live(record))host.track(stopNative(record).then(()=>finalize(record))).catch(error=>{report(record,error);revoke(record)})
      },Math.max(0,record.duration-activeTime(record)))
    }
    const validate=payload=>{
      const format=payload.format??'aac'
      check(typeof format==='string'&&['mp3','aac','wav','PCM'].includes(format),'invalid recorder format')
      const codec=support.formats[format]
      check(codec,`browser does not encode the requested ${format} format`,'unsupported')
      const {acceptedMimes,mimeType,backend}=codec
      if(backend==='media-recorder'){
        let available=false;try{available=env.MediaRecorder.isTypeSupported(mimeType)===true}catch{/* No replacement encoding is permitted. */}
        check(available,`browser no longer encodes the requested ${format} format`,'unsupported')
      }
      const duration=payload.duration??60_000,sampleRate=payload.sampleRate??8000,channels=payload.numberOfChannels??2,bitrate=payload.encodeBitRate??48000
      check(Number.isInteger(duration)&&duration>0&&duration<=600_000,'recording duration must be 1..600000 milliseconds')
      check([8000,11025,12000,16000,22050,24000,32000,44100,48000].includes(sampleRate),'unsupported recorder sample rate')
      check(channels===1||channels===2,'recorder needs one or two channels')
      if(backend!=='wav-worklet'||payload.encodeBitRate!==undefined){
        check(Number.isInteger(bitrate)&&bitrate>=16000&&bitrate<=320000,'recorder bitrate must be 16000..320000')
        const ranges={8000:[16000,48000],11025:[16000,48000],12000:[24000,64000],16000:[24000,96000],22050:[32000,128000],24000:[32000,128000],32000:[48000,192000],44100:[64000,320000],48000:[64000,320000]}
        check(bitrate>=ranges[sampleRate][0]&&bitrate<=ranges[sampleRate][1],'recorder bitrate is outside the baseline range for its sample rate')
      }
      check(backend!=='wav-worklet'||payload.encodeBitRate===undefined,'uncompressed PCM WAV cannot satisfy a compressed encodeBitRate option','unsupported')
      check(payload.frameSize===undefined,'browser recorder does not expose complete encoded frame callbacks','unsupported')
      check(payload.audioSource===undefined||payload.audioSource==='auto','browser recorder cannot select the requested native audio source','unsupported')
      check(payload.audioMode===undefined||payload.audioMode==='default','browser recorder cannot guarantee the requested native audio processing mode','unsupported')
      check(host.files?.persistent===true,'recording requires persistent private browser files','unsupported')
      check(!env.document?.hidden,'foreground microphone access required','permission_denied')
      return {format,acceptedMimes,mimeType,backend,duration,sampleRate,channels,bitrate}
    }
    host.register('wx.getRecorderManager', (payload, { context }) => {
      const owner={current:null,records:new Set(),generation:0,disposed:false}
      const dispose=async()=>{owner.disposed=true;owner.generation++;const errors=[];for(const record of [...owner.records])try{await record.dispose()}catch(error){errors.push(error)}if(errors.length)throw errors[0]}
      return ok(context.api,{objectId:host.object('RecorderManager',owner,dispose,payload.objectId)})
    })
    host.register('object:RecorderManager.start', async (payload, { context, signal }) => {
      const [owner,objectId]=host.getObject(payload,'RecorderManager');check(!owner.current,'recorder is already acquiring, recording or draining')
      const options=validate(payload),record={...options,owner,objectId,generation:++owner.generation,stream:null,recorder:null,tracks:new Map(),chunks:[],bytes:0,elapsed:0,segment:null,timer:null,ready:deferred(),terminal:deferred(),waiters:new Map(),actionAborts:new Map(),revoked:false,startIssued:false,stopObserved:false,stopRequested:false,finalized:false}
      record.clearTimer=()=>clearTimer(record)
      record.releaseRecorder=()=>record.recorder?.release?.()
      record.detach=()=>{for(const event of ['start','pause','resume','error','dataavailable','stop'])record.recorder[`on${event}`]=null}
      record.removeFile=async()=>{if(record.writeStarted){try{await host.files.remove(record.path)}catch(error){if(error?.name!=='NotFoundError')throw error}record.persisted=false;record.writeStarted=false}}
      record.dispose=()=>{
        if(record.disposing)return record.disposing
        record.revoked=true
        const operation=(async()=>{
          const errors=[]
          try{await host.release(record.clearTimer)}catch(error){errors.push(error)}
          try{await stopNative(record)}catch(error){errors.push(error);try{await cleanTracks(record)}catch(cleanup){errors.push(cleanup)}}
          if(!errors.length)await finalize(record)
          else throw errors[0]
        })()
        record.disposing=operation.finally(()=>{record.disposing=null});record.disposing.catch(()=>{});return record.disposing
      }
      owner.current=record;owner.records.add(record)
      const abort=()=>revoke(record);signal.addEventListener('abort',abort,{once:true})
      record.detachStartAbort=()=>signal.removeEventListener('abort',abort)
      const event=(name,callback)=>{if(record.stopObserved)return;callback?.();record.waiters.get(name)?.resolve();record.waiters.delete(name);if(live(record))emit(record,name[0].toUpperCase()+name.slice(1),{})}
      try {
        record.stream=await env.navigator.mediaDevices.getUserMedia({audio:{...(options.backend==='wav-worklet'?{}:{sampleRate:{exact:options.sampleRate}}),channelCount:{exact:options.channels}}})
        rememberTracks(record)
        // Install exact late-stream releases before checking the old owner's lease.
        if(!live(record)||signal.aborted||env.document?.hidden){record.ready.resolve();record.revoked=true;await host.release(record.dispose);throw retired()}
        const tracks=record.stream.getTracks();check(tracks.length===1&&tracks[0].kind==='audio','browser did not acquire one microphone track','unsupported')
        const settings=tracks[0].getSettings();check((options.backend==='wav-worklet'||settings.sampleRate===options.sampleRate)&&settings.channelCount===options.channels,'browser microphone settings do not match requested sample rate/channels','unsupported')
        if(options.backend==='wav-worklet'){
          record.recorder=new BrowserWavRecorder(env,record.stream,{sampleRate:options.sampleRate,channels:options.channels,duration:options.duration,maxBytes:MAX_BINARY_BYTES})
          await record.recorder.initialize(signal)
        }else record.recorder=new env.MediaRecorder(record.stream,{mimeType:options.mimeType,audioBitsPerSecond:options.bitrate})
        record.ready.resolve()
        check(!signal.aborted&&live(record),'recorder owner retired during encoder acquisition','cancelled')
        check(options.acceptedMimes.includes(mime(record.recorder.mimeType))&&record.recorder.audioBitsPerSecond===(options.backend==='wav-worklet'?options.sampleRate*options.channels*16:options.bitrate),'browser encoder did not accept the requested format/bitrate','unsupported')
        const started=deferred();record.waiters.set('start',started)
        record.recorder.onstart=()=>event('start',()=>{if(!record.stopRequested){record.segment=now();schedule(record)}})
        record.recorder.onpause=()=>event('pause',()=>{if(!record.stopRequested){record.elapsed=activeTime(record);record.segment=null}clearTimer(record)})
        record.recorder.onresume=()=>event('resume',()=>{if(!record.stopRequested){record.segment=now();schedule(record)}})
        record.recorder.onerror=event=>{if(!record.stopObserved&&live(record)){emit(record,'InterruptionBegin',{});report(record,event.error||new Error('native recording failed'));revoke(record)}}
        record.recorder.ondataavailable=event=>{
          if(!live(record)||record.stopObserved||!event.data?.size)return
          if(!record.acceptedMimes.includes(mime(event.data.type))||event.data.size>MAX_BINARY_BYTES-record.bytes){report(record,new Error('native encoded recording format/size exceeded its bound'));revoke(record);return}
          record.bytes+=event.data.size;record.chunks.push(event.data)
        }
        record.recorder.onstop=()=>{
          if(record.stopObserved)return
          record.elapsed=activeTime(record);record.segment=null;record.stopObserved=true
          for(const pending of record.waiters.values())pending.reject(new Error('native recorder stopped before its requested state event'));record.waiters.clear()
          record.terminal.resolve();host.track(finalize(record)).catch(error=>report(record,error))
        }
        record.startIssued=true
        try{record.recorder.start()}catch(error){if(record.recorder.state==='inactive'){record.startIssued=false;record.terminal.resolve()}throw error}
        await started.promise
        if(signal.aborted||!live(record))throw retired()
        return ok(context.api)
      } catch(error) {
        record.ready.resolve();record.revoked=true
        try{await host.release(record.dispose)}catch(cleanup){host.diagnostic(cleanup)}
        throw error
      }
    })
    for(const action of ['stop','pause','resume'])host.register(`object:RecorderManager.${action}`,async(payload,{context,signal})=>{
      const [owner]=host.getObject(payload,'RecorderManager'),record=owner.current;check(record?.recorder,'recorder has not started')
      const previous=record.actionAborts.get(action);if(previous)await host.release(previous.detach)
      const intent={detach:null},abort=()=>{if(record.actionAborts.get(action)===intent)revoke(record)}
      intent.detach=()=>signal.removeEventListener('abort',abort);record.actionAborts.set(action,intent);signal.addEventListener('abort',abort,{once:true})
      let successful=false
      try {
        if(action==='stop'){await stopNative(record);await finalize(record)}
        else {
          check(live(record)&&record.recorder.state===(action==='pause'?'recording':'paused'),`recorder cannot ${action} in its current state`)
          check(!record.waiters.has(action),`recorder ${action} is already pending`)
          const pending=deferred();record.waiters.set(action,pending)
          try{record.recorder[action]()}catch(error){record.waiters.delete(action);pending.reject(error);throw error}
          await pending.promise
        }
        if(signal.aborted||!current(record))throw retired()
        successful=true
        return ok(context.api)
      } catch(error){if(signal.aborted)revoke(record);throw error}finally{if(!successful)await host.release(intent.detach)}
    })
    for (const event of ['Start','Stop','Pause','Resume','Error','InterruptionBegin']) host.eventApis(`object:RecorderManager.on${event}`,undefined,event)
  }

export function installAudio(host) {
    const env=host.env
    const properties=owner=>{
      const audio=owner.decoder.audio
      return {src:owner.source,startTime:owner.startTime,autoplay:owner.autoplay,loop:owner.loop,volume:owner.volume,playbackRate:owner.playbackRate,
        currentTime:audio.currentTime,duration:Number.isFinite(audio.duration)?audio.duration:0,paused:audio.paused,
        buffered:audio.buffered?.length?audio.buffered.end(audio.buffered.length-1):0}
    }
    const alive=(owner,decoder)=>!host.closed&&owner.active&&owner.decoder===decoder&&host.objects.get(owner.objectId)?.value===owner
    const dispose=decoder=>{
      decoder.active=false;decoder.abort.abort()
      if(decoder.disposing)return decoder.disposing
      const operation=(async()=>{
        const errors=[]
        for(const stage of decoder.cleanup)if(!stage.done)try{await stage.run();stage.done=true}catch(error){errors.push(error)}
        if(errors.length)throw new AggregateError(errors,'audio decoder release failed')
      })()
      decoder.disposing=operation.finally(()=>{decoder.disposing=null});decoder.disposing.catch(error=>host.diagnostic(error));return decoder.disposing
    }
    const decoder=owner=>{
      const audio=new env.Audio();audio.preload='metadata';audio.autoplay=owner.autoplay;audio.loop=owner.loop;audio.volume=owner.volume;audio.playbackRate=owner.playbackRate
      const value={audio,active:true,abort:new AbortController(),url:null,releaseUrl:null,urlReleased:false,cleanup:[],playIntent:null}
      const add=run=>value.cleanup.push({run,done:false})
      // A decoder owns one source incarnation. Replacing src replaces the real
      // element too, so queued browser events cannot be mistaken for new media.
      add(()=>audio.pause());add(()=>audio.removeAttribute('src'));add(()=>audio.load())
      add(()=>{value.playIntent?.detach();value.playIntent=null})
      for(const [browserEvent,event] of [['play','Play'],['pause','Pause'],['ended','Ended'],['error','Error'],['canplay','Canplay'],['timeupdate','TimeUpdate'],['waiting','Waiting'],['seeking','Seeking'],['seeked','Seeked']]) {
        const listener=()=>{
          const isCurrent=()=>value.active&&alive(owner,value)
          if(!isCurrent())return
          const data=browserEvent==='error'?{errCode:audio.error?.code,errMsg:audio.error?.message,properties:properties(owner)}:{currentTime:audio.currentTime,duration:Number.isFinite(audio.duration)?audio.duration:0,properties:properties(owner)}
          if(!host.emit(event,data,owner.objectId,{coalesce:browserEvent==='timeupdate',isCurrent}))void host.release(value.dispose).catch(error=>host.diagnostic(error))
        }
        audio.addEventListener(browserEvent,listener);add(()=>audio.removeEventListener(browserEvent,listener))
      }
      const metadata=()=>{if(value.active&&alive(owner,value)&&owner.startTime)audio.currentTime=owner.startTime}
      audio.addEventListener('loadedmetadata',metadata);add(()=>audio.removeEventListener('loadedmetadata',metadata))
      add(()=>value.releaseUrl?.());value.dispose=()=>dispose(value)
      return value
    }
    const source=async(owner,path,signal,context)=>{
      check(typeof path==='string','audio source must be a string')
      const packaged=path&&!path.startsWith('wxfile://')&&!/^https?:\/\//i.test(path)
      if(packaged)check(typeof host.runtime.host_api_resource==='function'&&parse(host.runtime.host_services_protocol_json()).packagedApiResources==='1.0','packaged audio requires an installed verified-resource transport','unsupported')
      const previous=owner.decoder,current=decoder(owner),preceding=owner.sourceOperation
      let finished;const terminal=new Promise(resolve=>{finished=resolve});owner.sourceOperation=terminal
      owner.decoder=current;owner.source=path
      const retiring=host.release(previous.dispose);Promise.resolve(retiring).catch(error=>host.diagnostic(error))
      const cancel=()=>{try{void Promise.resolve(host.release(current.dispose)).catch(error=>host.diagnostic(error))}catch(error){host.diagnostic(error)}};signal.addEventListener('abort',cancel,{once:true})
      current.cleanup.push({run:()=>signal.removeEventListener('abort',cancel),done:false})
      try {
        if(preceding)await preceding
        await retiring
        check(!signal.aborted&&alive(owner,current),'audio source superseded','cancelled')
        if(path.startsWith('wxfile://')) {
          current.url=await host.files.objectUrl(path)
          current.releaseUrl=()=>{if(!current.urlReleased){host.files.releaseUrl(current.url);current.urlReleased=true}}
        } else if(packaged) {
          const bytes=await host.runtime.host_api_resource(JSON.stringify(context))
          check(bytes instanceof Uint8Array&&bytes.byteLength<=HOST_API_RESOURCE_MAX_BYTES,'packaged audio exceeds verified decoder limit')
          current.url=URL.createObjectURL(new Blob([bytes]))
          current.releaseUrl=()=>{if(!current.urlReleased){URL.revokeObjectURL(current.url);current.urlReleased=true}}
        } else if(path) {
          const response=await env.fetch(host.url(path),{credentials:'omit',redirect:'error',mode:'cors',signal:current.abort.signal})
          check(response.ok,'audio resource request failed')
          check(Number(response.headers.get('content-length')||0)<=MAX_BINARY_BYTES,'audio resource exceeds decoder limit')
          const reader=response.body?.getReader();check(reader,'bounded audio streaming reader is unavailable','unsupported')
          const chunks=[];let bytes=0
          try {for(;;){const result=await reader.read();if(result.done)break;bytes+=result.value.byteLength;check(bytes<=MAX_BINARY_BYTES,'audio resource exceeds decoder limit');chunks.push(result.value)}}
          catch(error){await reader.cancel();throw error}finally{reader.releaseLock()}
          current.url=URL.createObjectURL(new Blob(chunks,{type:response.headers.get('content-type')||'application/octet-stream'}))
          current.releaseUrl=()=>{if(!current.urlReleased){URL.revokeObjectURL(current.url);current.urlReleased=true}}
        }
        check(!signal.aborted&&current.active&&alive(owner,current),'audio source superseded','cancelled')
        if(current.url)current.audio.src=current.url
        else {current.audio.removeAttribute('src');current.audio.load()}
        return current
      } catch(error) {
        // Source acquisition can finish after an earlier disposer had no URL
        // yet. Register that exact late handle even when its decoder is gone.
        const errors=[error]
        // Invalidate native listeners/playback even if exact late URL release
        // fails. Both stable release handles remain available to close retry.
        try{await host.release(current.dispose)}catch(cleanup){errors.push(cleanup)}
        if(current.releaseUrl)try{await host.release(current.releaseUrl)}catch(cleanup){errors.push(cleanup)}
        if(errors.length>1)throw new AggregateError(errors,'audio acquisition and cleanup failed')
        throw error
      }
      finally{finished();if(owner.sourceOperation===terminal)owner.sourceOperation=null}
    }
    host.register('wx.createInnerAudioContext',(payload,{context})=>{
      check([...host.objects.values()].filter(value=>value.type==='InnerAudioContext').length<8,'audio context limit exceeded')
      const owner={objectId:null,active:true,source:'',startTime:0,autoplay:false,loop:false,volume:1,playbackRate:1,decoder:null,sourceOperation:null}
      owner.decoder=decoder(owner)
      owner.objectId=host.object('InnerAudioContext',owner,()=>{owner.active=false;return dispose(owner.decoder)},payload.objectId)
      return ok(context.api,{objectId:owner.objectId,properties:properties(owner)})
    })
    for(const member of ['src','startTime','autoplay','loop','volume','playbackRate','currentTime','duration','paused','buffered'])host.register(`object:InnerAudioContext.${member}`,async(payload,{context,signal})=>{
      const [owner]=host.getObject(payload,'InnerAudioContext')
      if(payload.action==='set') {
        check(!['currentTime','duration','paused','buffered'].includes(member),`${member} is read-only`)
        if(member==='src') {
          const operation=source(owner,payload.value,signal,context),target=owner.decoder
          try{await operation}catch(error){
            const isCurrent=()=>alive(owner,target)&&!signal.aborted
            if(error?.code!=='cancelled'&&isCurrent())host.emit('Error',{errMsg:error.errMsg||error.message,...(error.errCode===undefined?{}:{errCode:error.errCode}),properties:properties(owner)},owner.objectId,{coalesce:false,isCurrent})
            throw error
          }
        }
        else if(member==='startTime'){check(Number.isFinite(payload.value)&&payload.value>=0,'startTime must be nonnegative');owner.startTime=payload.value}
        else {
          check(owner.decoder.active&&alive(owner,owner.decoder),'audio decoder retired','cancelled')
          if(member==='volume')check(Number.isFinite(payload.value)&&payload.value>=0&&payload.value<=1,'volume must be in 0..1')
          else if(member==='playbackRate')check(Number.isFinite(payload.value)&&payload.value>=.5&&payload.value<=2,'playbackRate must be in 0.5..2')
          else check(typeof payload.value==='boolean',`${member} must be boolean`)
          owner.decoder.audio[member]=payload.value;owner[member]=owner.decoder.audio[member]
        }
      }
      return ok(context.api,{properties:properties(owner)})
    })
    for(const action of ['play','pause','stop','seek','destroy'])host.register(`object:InnerAudioContext.${action}`,async(payload,{context,signal})=>{
      const [owner,objectId]=host.getObject(payload,'InnerAudioContext'),current=owner.decoder,audio=current.audio
      check(payload.src===undefined,'set the audio src property before playback')
      if(action==='destroy'){await host.destroyObject(objectId);return ok(context.api)}
      check(current.active&&alive(owner,current),'audio decoder retired','cancelled')
      if(action==='play') {
        current.playIntent?.detach()
        const intent={detach:()=>signal.removeEventListener('abort',cancel)}
        const cancel=()=>{if(current.playIntent===intent)try{void Promise.resolve(host.release(current.dispose)).catch(error=>host.diagnostic(error))}catch(error){host.diagnostic(error)}}
        current.playIntent=intent;signal.addEventListener('abort',cancel,{once:true})
        await audio.play()
      }
      else if(action==='pause')audio.pause()
      else if(action==='stop'){audio.pause();audio.currentTime=0;host.emit('Stop',{},objectId,{coalesce:false,isCurrent:()=>current.active&&alive(owner,current)})}
      else {const position=payload.position??payload.args?.[0];check(Number.isFinite(position)&&position>=0,'seek position must be nonnegative');audio.currentTime=position}
      check(!signal.aborted&&current.active&&alive(owner,current),'audio owner retired or source replaced','cancelled')
      return ok(context.api,{properties:properties(owner)})
    })
    for(const event of ['Play','Pause','Stop','Ended','Error','Canplay','TimeUpdate','Waiting','Seeking','Seeked'])host.eventApis(`object:InnerAudioContext.on${event}`,`object:InnerAudioContext.off${event}`,event)
  }

