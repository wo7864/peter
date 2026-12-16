/** 마이크 녹음. 소리는 메모리에만 두고, 받아 적기가 끝나면 버린다. */

/** 녹음 한도(ms). */
export const MAX_RECORD_MS = 120_000

export interface Recording {
  /** 지금 소리 크기(0~1). 파형에 쓴다. */
  level: () => number
  stop: () => Promise<{ blob: Blob; ms: number }>
  cancel: () => void
}

/** Android는 webm(opus), 아이폰 Safari는 mp4(aac)로 녹음한다. */
const TYPES = ['audio/webm;codecs=opus', 'audio/mp4']

export async function startRecording(): Promise<Recording> {
  if (!navigator.mediaDevices?.getUserMedia || typeof MediaRecorder === 'undefined') {
    throw new Error('이 화면에서는 마이크를 쓸 수 없습니다. HTTPS 주소로 열어 주세요.')
  }
  const stream = await navigator.mediaDevices.getUserMedia({ audio: true }).catch((cause: unknown) => {
    const denied = cause instanceof DOMException && cause.name === 'NotAllowedError'
    throw new Error(denied ? '마이크 권한이 꺼져 있습니다.' : `마이크를 열 수 없습니다: ${String(cause)}`)
  })
  const mimeType = TYPES.find((type) => MediaRecorder.isTypeSupported(type))
  const recorder = new MediaRecorder(stream, mimeType ? { mimeType } : undefined)
  const chunks: Blob[] = []
  recorder.ondataavailable = (event) => {
    if (event.data.size > 0) chunks.push(event.data)
  }

  const audio = new AudioContext()
  const analyser = audio.createAnalyser()
  analyser.fftSize = 512
  audio.createMediaStreamSource(stream).connect(analyser)
  const samples = new Uint8Array(analyser.fftSize)

  const release = () => {
    stream.getTracks().forEach((track) => track.stop())
    void audio.close()
  }
  const started = performance.now()
  recorder.start()

  return {
    level: () => {
      analyser.getByteTimeDomainData(samples)
      let peak = 0
      for (const sample of samples) peak = Math.max(peak, Math.abs(sample - 128))
      return Math.min(1, peak / 64)
    },
    stop: () =>
      new Promise((resolve) => {
        const ms = Math.round(performance.now() - started)
        recorder.onstop = () => {
          release()
          resolve({ blob: new Blob(chunks, { type: recorder.mimeType }), ms })
        }
        recorder.stop()
      }),
    cancel: () => {
      if (recorder.state !== 'inactive') recorder.stop()
      release()
    },
  }
}

/** `72_000` → `1:12`. */
export function clock(ms: number): string {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}
