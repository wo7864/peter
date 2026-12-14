import react from '@vitejs/plugin-react'
import { configDefaults, defineConfig } from 'vitest/config'

// `AGENT_SERVER`로 다른 포트의 서버(예: 게임 전용 서버)를 볼 수 있다.
const SERVER = process.env.AGENT_SERVER ?? 'http://127.0.0.1:7878'

// 개발 중에는 Vite가 API와 WebSocket을 Rust 서버로 프록시한다(같은 Origin 유지, CORS 불필요).
export default defineConfig({
  plugins: [react()],
  // Playwright 명세(e2e, e2e-ui)는 vitest가 아니라 playwright가 돌린다.
  test: { exclude: [...configDefaults.exclude, 'e2e/**', 'e2e-ui/**'] },
  server: {
    proxy: {
      '/api': { target: SERVER, changeOrigin: true },
      '/ws': { target: SERVER, changeOrigin: true, ws: true },
    },
  },
})
