import { Modal } from './Modal'
import { answerConfirm, usePendingConfirm } from './confirmStore'

/** 확인창을 그리는 곳. 앱에 하나만 둔다. */
export function ConfirmHost() {
  const pending = usePendingConfirm((state) => state.pending)
  if (!pending) return null
  return (
    <Modal title="확인" className="confirm-dialog" header={false} onClose={() => answerConfirm(false)}>
      <p className="confirm-message">{pending.message}</p>
      <div className="modal-actions">
        <button type="button" onClick={() => answerConfirm(false)}>
          취소
        </button>
        <button type="button" className="primary" onClick={() => answerConfirm(true)} autoFocus>
          {pending.confirmLabel}
        </button>
      </div>
    </Modal>
  )
}
