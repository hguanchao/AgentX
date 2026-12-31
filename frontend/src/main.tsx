import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import App from '@/App'
import { ToastProvider } from '@/components/Toast'
import { loadModelsDevCatalog } from '@/utils/modelsDev'
import '@/styles/tokens.css'
import '@/styles/global.css'

const container = document.getElementById('root')
if (!container) {
  throw new Error('Root element #root not found')
}

void loadModelsDevCatalog().finally(() => {
  createRoot(container).render(
    <StrictMode>
      <ToastProvider>
        <App />
      </ToastProvider>
    </StrictMode>,
  )
})