import { useState } from 'react'
import { ExternalLink, Github, UserRound } from 'lucide-react'
import { openUrl } from '@tauri-apps/plugin-opener'

const repositoryUrl = 'https://github.com/Kamikawaaa/jmcomic-rs'
const profileUrl = 'https://github.com/Kamikawaaa'

function AboutPage() {
  const [error, setError] = useState<string | null>(null)

  async function openExternalUrl(url: string) {
    try {
      await openUrl(url)
      setError(null)
    } catch {
      setError('无法打开链接，请检查设备上的浏览器设置。')
    }
  }

  return (
    <div className="content about-content">
      <section className="page-heading">
        <h1>关于</h1>
        <p>JMComic 下载器</p>
      </section>

      <section className="about-card developer-card">
        <div className="developer-avatar"><UserRound size={25} /></div>
        <div className="developer-details">
          <span className="about-label">开发者</span>
          <h2>Kamikawa</h2>
          <button className="about-link profile-link" onClick={() => void openExternalUrl(profileUrl)}>
            <Github size={15} />@Kamikawaaa<ExternalLink size={13} />
          </button>
        </div>
      </section>

      <section className="about-card project-card">
        <div className="about-section-heading">
          <h2>项目</h2>
          <span>v0.1.0</span>
        </div>
        <p>面向桌面与 Android 的 JMComic 下载器</p>
        <div className="project-meta">
          <span>Rust</span><span>Tauri 2</span><span>React</span>
        </div>
        <button className="repository-link" onClick={() => void openExternalUrl(repositoryUrl)}>
          <Github size={16} />
          <span>GitHub 仓库</span>
          <ExternalLink size={15} />
        </button>
      </section>

      {error && <div className="about-error" role="status">{error}</div>}
    </div>
  )
}

export default AboutPage
