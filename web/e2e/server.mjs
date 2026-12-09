// E2E용 Peter 서버. 가짜 Claude CLI와 임시 데이터 폴더로 따로 띄운다(사용 중인 서버·DB·.env에 손대지 않는다).
import { spawn } from 'node:child_process'
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const here = dirname(fileURLToPath(import.meta.url))
const server = resolve(here, '../../server')
const exe = process.platform === 'win32' ? '.exe' : ''
const port = process.env.E2E_PORT ?? '17878'

const home = mkdtempSync(join(tmpdir(), 'peter-ui-e2e-'))
const work = join(home, 'work')
mkdirSync(work)
writeFileSync(join(home, 'empty.env'), '')

const child = spawn(join(server, 'target/debug', `agent-server${exe}`), [], {
  stdio: 'inherit',
  env: {
    ...process.env,
    HOME: home,
    USERPROFILE: home,
    AGENT_ENV_FILE: join(home, 'empty.env'),
    AGENT_PORT: port,
    AGENT_TOKEN: 'e2e-ui-token',
    AGENT_WEB_ORIGIN: `http://127.0.0.1:${port}`,
    AGENT_DB: join(home, 'agent.db'),
    AGENT_BACKEND: 'claude',
    CLAUDE_BIN: join(server, 'target/debug', `fake-claude${exe}`),
    AGENT_TOOLSETS: 'agent',
    AGENT_SELF_HEAL: 'false',
    AGENT_SELF_HEAL_RUST: 'false',
    AGENT_RESUME_INTERRUPTED: '0',
    AGENT_WEB_DIST: resolve(here, '../dist'),
    AGENT_BROWSER_PROFILE: join(home, 'browser-profile'),
    AGENT_BROWSER_WEBVIEW: join(home, 'browser-webview'),
    AGENT_CODEX_HOME: join(home, 'codex-home'),
    AGENT_VAPID_FILE: join(home, 'vapid.json'),
    AGENT_PUBLIC_HOST: 'localhost',
  },
})

const stop = () => {
  child.kill()
  rmSync(home, { recursive: true, force: true })
}
child.on('exit', (code) => {
  rmSync(home, { recursive: true, force: true })
  process.exit(code ?? 0)
})
for (const signal of ['SIGINT', 'SIGTERM', 'SIGBREAK']) process.on(signal, stop)
