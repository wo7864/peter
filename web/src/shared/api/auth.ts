/**
 * 이 탭이 서버에 쓰는 인증 토큰. 토큰은 앱 전체에 하나뿐이라, API 함수와 소켓이 매번 인자로
 * 받지 않고 여기서 읽는다. 토큰이 바뀌면 앱이 트리를 다시 만들기 때문에(`App`의 `key`) 화면은 항상 현재 값을 본다.
 */
let current = ''

export function setAuthToken(token: string): void {
  current = token
}

export function authToken(): string {
  return current
}
