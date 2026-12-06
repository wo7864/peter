/**
 * 실행 환경(Tauri 네이티브 앱 vs 일반 웹 브라우저) 판별.
 * 기능 코드가 Tauri 전역 객체나 모듈을 직접 참조하지 않도록 이 경계에 모은다.
 */

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}
