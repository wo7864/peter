const KEYFRAME_FLAG = 1

/** 브라우저가 WebCodecs H.264 디코딩을 지원하는지. */
export function canDecodeH264(): boolean {
  return typeof VideoDecoder !== 'undefined' && typeof EncodedVideoChunk !== 'undefined'
}

/**
 * 서버가 보낸 H.264 패킷(`[플래그 1바이트][Annex-B 프레임]`)을 디코딩해 캔버스에 그린다.
 * 키프레임 전의 프레임은 디코딩할 수 없으므로 버린다.
 */
export class H264Player {
  private decoder: VideoDecoder | null = null
  private waitingForKey = true
  private readonly canvas: HTMLCanvasElement
  private readonly onFrame: () => void
  private readonly onError: (message: string) => void

  constructor(canvas: HTMLCanvasElement, onFrame: () => void, onError: (message: string) => void) {
    this.canvas = canvas
    this.onFrame = onFrame
    this.onError = onError
  }

  /** 새 코덱 설정(SPS)이 오면 디코더를 새로 만든다. */
  configure(codec: string): void {
    this.closeDecoder()
    const decoder = new VideoDecoder({
      output: (frame) => this.draw(frame),
      error: (error) => this.onError(`영상 디코딩 실패: ${error.message}`),
    })
    decoder.configure({ codec, optimizeForLatency: true })
    this.decoder = decoder
    this.waitingForKey = true
  }

  decode(packet: ArrayBuffer): void {
    const decoder = this.decoder
    if (!decoder || decoder.state !== 'configured') return
    const bytes = new Uint8Array(packet)
    const keyframe = (bytes[0] & KEYFRAME_FLAG) !== 0
    if (this.waitingForKey && !keyframe) return
    this.waitingForKey = false
    decoder.decode(
      new EncodedVideoChunk({
        type: keyframe ? 'key' : 'delta',
        timestamp: Math.round(performance.now() * 1000),
        data: bytes.subarray(1),
      }),
    )
  }

  close(): void {
    this.closeDecoder()
  }

  private closeDecoder(): void {
    if (this.decoder && this.decoder.state !== 'closed') this.decoder.close()
    this.decoder = null
  }

  private draw(frame: VideoFrame): void {
    const { displayWidth: width, displayHeight: height } = frame
    if (this.canvas.width !== width || this.canvas.height !== height) {
      this.canvas.width = width
      this.canvas.height = height
    }
    this.canvas.getContext('2d')?.drawImage(frame, 0, 0, width, height)
    frame.close()
    this.onFrame()
  }
}
