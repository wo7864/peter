import { defineConfig } from '@playwright/test'

const port = process.env.E2E_PORT ?? '17878'

// 실제 웹 UI(`npm run build`의 dist)를 가짜 CLI로 띄운 Peter 서버에 붙여 시험한다. 먼저 `cargo build -p app -p e2e`.
// 브라우저는 PC에 깔린 Chrome을 쓴다(내려받지 않음). 서버는 17878(`E2E_PORT`)에 임시 데이터로 따로 뜬다.
export default defineConfig({
  testDir: 'e2e',
  testMatch: '*.spec.ts',
  timeout: 60_000,
  expect: { timeout: 15_000 },
  fullyParallel: false,
  workers: 1,
  reporter: 'list',
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    channel: 'chrome',
    headless: true,
    trace: 'off',
  },
  webServer: {
    command: 'node e2e/server.mjs',
    url: `http://127.0.0.1:${port}/`,
    timeout: 60_000,
    reuseExistingServer: false,
    stdout: 'ignore',
    stderr: 'pipe',
  },
})
