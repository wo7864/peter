import { defineConfig } from '@playwright/test'

const port = process.env.UI_PORT ?? '15173'

// 가짜 백엔드로 웹 UI만 시험한다(서버·CLI 없음). 데스크톱·모바일 두 크기에서 같은 시험과 화면 비교를 돌린다.
// 화면 기준 사진은 `e2e-ui/__screenshots__`에 있다. 바꾸려면 `npm run test:visual:update`.
export default defineConfig({
  testDir: 'e2e-ui',
  testMatch: '*.spec.ts',
  timeout: 30_000,
  expect: { timeout: 10_000, toHaveScreenshot: { animations: 'disabled', caret: 'hide', maxDiffPixelRatio: 0.002 } },
  fullyParallel: true,
  reporter: 'list',
  snapshotPathTemplate: '{testDir}/__screenshots__/{projectName}/{testFilePath}/{arg}{ext}',
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    channel: 'chrome',
    headless: true,
    trace: 'off',
    colorScheme: 'dark',
    reducedMotion: 'reduce',
    locale: 'ko-KR',
    timezoneId: 'Asia/Seoul',
    serviceWorkers: 'block',
  },
  projects: [
    { name: 'desktop', use: { viewport: { width: 1440, height: 900 } } },
    { name: 'mobile', use: { viewport: { width: 390, height: 844 }, hasTouch: true, deviceScaleFactor: 2 } },
  ],
  webServer: {
    command: `npx vite --port ${port} --strictPort --host 127.0.0.1`,
    url: `http://127.0.0.1:${port}/`,
    timeout: 60_000,
    reuseExistingServer: false,
    stdout: 'ignore',
    stderr: 'pipe',
  },
})
