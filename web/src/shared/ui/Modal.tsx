import { useEffect, useRef, type ReactNode } from "react";
import { Layer } from "./Layer";
import { useLeave } from "./motion";
import "./ui.css";

/** 열려 있는 대화상자들. Esc는 맨 위(마지막으로 연) 것만 닫는다. */
const openModals: symbol[] = [];

interface Props {
  title: string;
  onClose: () => void;
  children: ReactNode;
  /** 배경에 더할 클래스. */
  backdropClassName?: string;
  /** 패널에 더할 클래스. 안쪽 배치와 크기는 기능별 CSS가 정한다. */
  className?: string;
  /** 제목 줄(제목 + 닫기 버튼)을 그린다. 안쪽에서 제목을 직접 그리면 끈다. */
  header?: boolean;
  /** Tab으로 대화상자 경계를 넘으면 반대편으로 이동한다. */
  trapFocus?: boolean;
}

/**
 * 가운데 뜨는 대화상자. Esc나 바깥 누르기로 닫고, 열려 있는 동안 초점을 대화상자에 두었다가 닫으면 돌려준다.
 * 바깥으로 닫는 것은 누르기와 떼기가 모두 바깥에서 일어났을 때만이라, 글을 끌어 고르다 바깥에서 놓아도 닫히지 않는다.
 */
export function Modal({
  title,
  onClose,
  children,
  className,
  backdropClassName,
  header = true,
  trapFocus = false,
}: Props) {
  const panel = useRef<HTMLDivElement>(null);
  const backdrop = useRef<HTMLDivElement>(null);
  useLeave(backdrop, "dialog");
  // 부모가 매번 새 함수를 넘겨도 초점을 다시 옮기지 않도록 최신 값만 기억한다.
  const close = useRef(onClose);
  useEffect(() => {
    close.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null;
    // 안쪽에 autoFocus 칸이 이미 초점을 잡았으면 그대로 둔다.
    if (!panel.current?.contains(document.activeElement))
      panel.current?.focus();
    const id = Symbol("modal");
    openModals.push(id);
    const onKey = (event: KeyboardEvent) => {
      if (
        openModals[openModals.length - 1] !== id ||
        event.isComposing ||
        event.defaultPrevented
      )
        return;
      if (event.key === "Escape") close.current();
      if (event.key !== "Tab" || !trapFocus || !panel.current) return;
      const items = Array.from(
        panel.current.querySelectorAll<HTMLElement>(
          "button:enabled, input:enabled, select:enabled, textarea:enabled, a[href], [tabindex]",
        ),
      ).filter(
        (item) => item.tabIndex >= 0 && item.getClientRects().length > 0,
      );
      const first = items[0] ?? panel.current;
      const last = items[items.length - 1] ?? panel.current;
      if (
        document.activeElement === (event.shiftKey ? first : last) ||
        !items.includes(document.activeElement as HTMLElement)
      ) {
        event.preventDefault();
        const destination = event.shiftKey ? last : first;
        destination.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      openModals.splice(openModals.indexOf(id), 1);
      previous?.focus?.();
    };
  }, [trapFocus]);

  const pressedOutside = useRef(false);

  return (
    <Layer>
      <div
        ref={backdrop}
        className={
          backdropClassName
            ? `modal-backdrop ${backdropClassName}`
            : "modal-backdrop"
        }
        role="presentation"
        onMouseDown={(event) => {
          pressedOutside.current = event.target === event.currentTarget;
        }}
        onClick={(event) => {
          if (pressedOutside.current && event.target === event.currentTarget)
            onClose();
          pressedOutside.current = false;
        }}
      >
        <div
          ref={panel}
          className={className ? `modal ${className}` : "modal"}
          role="dialog"
          aria-modal="true"
          aria-label={title}
          tabIndex={-1}
        >
          {header && (
            <div className="modal-head">
              <h2>{title}</h2>
              <button
                type="button"
                className="modal-close tiny"
                onClick={onClose}
                aria-label="닫기"
              >
                ✕
              </button>
            </div>
          )}
          {children}
        </div>
      </div>
    </Layer>
  );
}
