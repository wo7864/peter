import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import 'wanted-sans/fonts/webfonts/variable/split/WantedSansVariable.css'
import './index.css'
import './shared/ui/motion.css'
import { App } from './app/App.tsx'
import { WidgetApp } from './features/widget/WidgetApp'
import { TitleBar } from './features/workspace/TitleBar'
import { trackAppBadge } from './shared/platform/badge'
import { registerServiceWorker } from './shared/platform/push'
import { initTheme } from './shared/platform/theme'
import { trackVisualViewport } from './shared/platform/viewport'
import { widgetName } from './shared/platform/widget'
import { bindFullscreenKey } from './shared/platform/window'

initTheme()

const root = document.getElementById('root')
if (!root) throw new Error('#root element not found')

const widget = widgetName()
if (!widget) {
  // 홈 화면 앱(PWA)의 Web Push 알림과 오프라인 앱 셸.
  registerServiceWorker()
  trackVisualViewport()
  trackAppBadge()
  bindFullscreenKey()
}

createRoot(root).render(
  <StrictMode>
    {widget ? (
      <WidgetApp name={widget} />
    ) : (
      <>
        <TitleBar />
        <App />
      </>
    )}
  </StrictMode>,
)
