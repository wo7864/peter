import { spawn } from 'node:child_process'
import { closeSync, mkdirSync, openSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { resolve } from 'node:path'
import { parseArgs } from 'node:util'
import { chromium } from '@playwright/test'
import { createServer } from 'vite'

const { values } = parseArgs({ options: {
  full: { type: 'boolean' }, soak: { type: 'boolean' },
  capture: { type: 'boolean' }, grep: { type: 'string' },
} })
if (values.soak && (values.full || values.capture)) throw Error('--soak은 별도 실행하세요.')
const suite = values.soak ? 'goal-soak|peter-soak' : values.full ? '(?!goal-soak)[^/\\\\]+' : 'peter|peter-stability|peter-soak|widget|mobile|goals|overlay'
const dir = resolve('test-results', 'peter', Date.now().toString())
const log = resolve(dir, 'playwright.log')
mkdirSync(dir, { recursive: true })

// 원본은 그대로 보관하고 PC와 휴대폰을 나란히 볼 수 있는 축소본만 만든다.
async function overview() {
  const files = readdirSync(dir).filter(name => /^peter[-a-z]+\.png$/.test(name))
  if (!files.length) return
  const browser = await chromium.launch({ channel: 'chrome' })
  try {
    const page = await browser.newPage({ viewport: { width: 888, height: 1 } })
    const images = files.sort().map(name => {
      const src = readFileSync(resolve(dir, name)).toString('base64')
      return '<div>' + name + '<img src="data:image/png;base64,' + src + '"></div>'
    })
    await page.setContent('<style>body{margin:8px;background:#ddd;font:13px/22px sans-serif;display:grid;grid-template-columns:704px 160px;gap:8px} img{width:100%;display:block}</style>' + images.join(''))
    await page.screenshot({ path: resolve(dir, 'overview.png'), fullPage: true })
    console.log('캡처 ' + files.length + '장 · overview.png')
  } finally { await browser.close() }
}

const server = await createServer({ server: { host: '127.0.0.1', port: 0, watch: null, hmr: false } })
try {
  await server.listen()
  const env = { ...process.env, UI_PORT: String(server.httpServer.address().port) }
  if (values.capture) env.PETER_CAPTURE_DIR = dir
  if (values.soak) env.PETER_SOAK = '1'
  const args = ['node_modules/@playwright/test/cli.js', 'test', '-c', 'playwright.peter.config.ts',
    values.soak ? '--workers=4' : '--workers=3', '--update-snapshots=none', '--output', resolve(dir, 'results'), '(^|[/\\\\])(' + suite + ')\\.spec\\.ts$']
  if (values.grep) args.push('--grep', values.grep)
  console.log('결과 폴더 ' + dir)
  const fd = openSync(log, 'w')
  try {
    process.exitCode = await new Promise((done, fail) => {
      const child = spawn(process.execPath, args, { env, stdio: ['ignore', fd, fd] })
      child.once('error', fail)
      child.once('exit', code => done(code ?? 1))
    })
  } finally { closeSync(fd) }
} finally { await server.close() }

const lines = readFileSync(log, 'utf8').split(/\r?\n/).filter(Boolean)
const counts = lines.filter(line => /^\s*\d+ (passed|failed|skipped|flaky|interrupted|did not run)/.test(line))
console.log(counts.map(s => s.trim()).join(' · ') + ' | playwright.log ' + statSync(log).size + ' bytes')
if (process.exitCode) {
  const issues = lines.filter(line => /^\s*(\d+\) |Error:|Expected:|Received:)/.test(line))
  for (const issue of (issues.length ? issues : lines.slice(-5)).slice(0, 6)) console.error(issue.slice(0, 180))
}
if (values.capture) await overview()
