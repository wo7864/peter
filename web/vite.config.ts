import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

const SERVER = 'http://127.0.0.1:7878'

// 개발 중에는 Vite가 API와 WebSocket을 Rust 서버로 프록시한다(같은 Origin 유지, CORS 불필요).
export default defineConfig({
  plugins: [react()],
  server: {
    proxy: {
      '/api': { target: SERVER, changeOrigin: true },
      '/ws': { target: SERVER, changeOrigin: true, ws: true },
    },
  },
})
