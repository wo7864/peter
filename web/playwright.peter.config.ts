import config from './playwright.ui.config'

// 실행기가 같은 프로세스에서 Vite를 시작하고 종료한다.
export default { ...config, webServer: undefined }
