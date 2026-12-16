import { useCallback } from 'react'
import { PageTalk, type TalkKind } from '../talk/PageTalk'
import { splitContext, withContext, type Picked, type Range } from './model'

const KIND: TalkKind = {
  api: 'tokens',
  storageKey: 'peter.tokensTalk',
  title: '토큰 상담',
  intro: '토큰을 어디서 많이 쓰는지 찾고, 줄일 방법을 의논할 수 있어요.',
  suggestions: ['어디서 가장 많이 쓰는지 알려줘', '이어 하는 턴이 왜 커졌는지 알려줘', '토큰을 줄이는 방법을 추천해줘'],
  placeholder: '토큰에 대해 물어보세요',
  busy: { tokens_read: '토큰 기록을 읽는 중…' },
  auto: { label: 'Gemini Neon', note: '기본. 모든 질문을 Neon이 맡아요' },
  privacy: '고른 모델의 회사로 질문과 토큰 집계가 전송돼요.',
  split: splitContext,
}

interface Props {
  range: Range
  /** 화면에서 고른 역할·항목. 메시지에 함께 보낸다. */
  picked: Picked | null
  onUnpick: () => void
  /** 화면의 "물어보기"가 시킨 말. 열리자마자 보낸다. */
  request: string | null
  onRequestSent: () => void
  onClose: () => void
}

/** 토큰 상담. */
export function TokenTalk({ range, picked, ...rest }: Props) {
  const wrap = useCallback((text: string) => withContext(text, range, picked), [range, picked])
  return <PageTalk kind={KIND} picked={picked?.label ?? null} wrap={wrap} {...rest} />
}
