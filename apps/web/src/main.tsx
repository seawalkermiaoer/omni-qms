import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { App } from '@/App'
import { createApiClient } from '@/shared/api/client'
import { createQmsApi } from '@/shared/api/qms'
import { createQmsDataApi } from '@/shared/api/qmsData'
import { createObjectsApi } from '@/shared/api/objects'
import { TOKEN_STORAGE_KEY } from '@/shared/auth/session'
import '@/tailwind.css'
import '@/styles.css'
import '@/themes.css'

const storage = window.sessionStorage

const client = createApiClient({
  baseUrl: import.meta.env.VITE_API_BASE_URL ?? '',
  getToken: () => storage.getItem(TOKEN_STORAGE_KEY),
})

const container = document.getElementById('root')
if (container === null) throw new Error('缺少 #root 挂载节点')

createRoot(container).render(
  <StrictMode>
    <App
      api={createQmsApi(client)}
      dataApi={createQmsDataApi(client)}
      objectsApi={createObjectsApi(client)}
      storage={storage}
    />
  </StrictMode>,
)
