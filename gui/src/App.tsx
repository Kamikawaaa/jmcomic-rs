import { useEffect, useMemo, useState } from 'react'
import {
  ArrowRight,
  BookOpen,
  Check,
  CheckCheck,
  ChevronDown,
  CircleAlert,
  Download,
  ExternalLink,
  FileArchive,
  FileImage,
  FileText,
  Folder,
  FolderOpen,
  Image as ImageIcon,
  Info,
  LoaderCircle,
  Search,
  X,
} from 'lucide-react'
import {
  chooseOutputDirectory,
  errorMessage,
  getDefaultOutputDirectory,
  lookupAlbum,
  openOutputFolder,
  startDownload,
  type Album,
  type DownloadFormat,
  type DownloadProgress,
} from './api'
import AboutPage from './AboutPage'

type LookupState = 'idle' | 'loading' | 'found' | 'error'
type AppPage = 'download' | 'about'
type FormatOption = { id: DownloadFormat; label: string; description: string; icon: typeof FileImage }

const formats: FormatOption[] = [
  { id: 'images', label: '图片', description: '原图文件', icon: FileImage },
  { id: 'zip', label: 'ZIP', description: '压缩归档', icon: FileArchive },
  { id: 'pdf', label: 'PDF', description: '阅读文档', icon: FileText },
]

function App() {
  const [page, setPage] = useState<AppPage>('download')
  const [input, setInput] = useState('')
  const [lookupState, setLookupState] = useState<LookupState>('idle')
  const [album, setAlbum] = useState<Album | null>(null)
  const [selected, setSelected] = useState<string[]>([])
  const [format, setFormat] = useState<DownloadFormat>('pdf')
  const [outputDir, setOutputDir] = useState('我的漫画')
  const [progress, setProgress] = useState<DownloadProgress | null>(null)
  const [isDownloading, setIsDownloading] = useState(false)
  const [result, setResult] = useState<string | null>(null)
  const [resultPath, setResultPath] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [showAll, setShowAll] = useState(false)
  const [coverFailed, setCoverFailed] = useState(false)

  const visibleChapters = useMemo(
    () => (showAll ? album?.chapters ?? [] : (album?.chapters ?? []).slice(0, 4)),
    [album, showAll],
  )
  const selectedPages = useMemo(
    () => {
      if (album && selected.length === album.chapters.length && album.totalPages !== undefined) {
        return album.totalPages
      }
      const selectedChapters = album?.chapters.filter((chapter) => selected.includes(chapter.id)) ?? []
      if (selectedChapters.some((chapter) => chapter.pageCount === undefined)) return null
      return selectedChapters.reduce((sum, chapter) => sum + (chapter.pageCount ?? 0), 0)
    },
    [album, selected],
  )

  useEffect(() => {
    void getDefaultOutputDirectory()
      .then(setOutputDir)
      .catch((cause: unknown) => setError(errorMessage(cause, '无法获取默认保存位置')))
  }, [])

  async function handleLookup(value = input) {
    const trimmed = value.trim()
    if (!trimmed) {
      setError('请输入 JM 号或漫画链接')
      return
    }
    setInput(value)
    setLookupState('loading')
    setError(null)
    setResult(null)
    setResultPath(null)
    setProgress(null)
    try {
      const found = await lookupAlbum(trimmed)
      setAlbum(found)
      setCoverFailed(false)
      setSelected(found.chapters.map((chapter) => chapter.id))
      setLookupState('found')
    } catch (cause) {
      setAlbum(null)
      setLookupState('error')
      setError(errorMessage(cause, '查询失败，请检查 JM 号或网络连接'))
    }
  }

  function toggleChapter(id: string) {
    setSelected((current) => {
      return current.includes(id) ? current.filter((chapterId) => chapterId !== id) : [...current, id]
    })
    setResult(null)
  }

  async function handleChooseFolder() {
    try {
      const directory = await chooseOutputDirectory(outputDir)
      if (directory) setOutputDir(directory)
    } catch (cause) {
      setError(errorMessage(cause, '无法打开文件夹选择器'))
    }
  }

  async function handleDownload() {
    if (!album || selected.length === 0 || isDownloading) return
    setError(null)
    setResult(null)
    setResultPath(null)
    setIsDownloading(true)
    try {
      const finished = await startDownload(
        {
          target: album.downloadTarget,
          chapters: selected.length === album.chapters.length ? undefined : selected,
          format,
          outputDir,
        },
        setProgress,
      )
      setResult(`已下载 ${finished.imageCount} 页`)
      setResultPath(finished.outputPath)
    } catch (cause) {
      setError(errorMessage(cause, '下载失败，请稍后重试'))
    } finally {
      setIsDownloading(false)
    }
  }

  async function handleOpenOutputFolder() {
    if (!resultPath) return
    try {
      await openOutputFolder(resultPath)
    } catch (cause) {
      setError(errorMessage(cause, '无法打开保存文件夹'))
    }
  }

  const isQueryLoading = lookupState === 'loading'
  const complete = progress?.state === 'complete' && !isDownloading
  const percent = progress && progress.total > 0 ? Math.min(100, Math.round((progress.current / progress.total) * 100)) : 0

  return (
    <div className="app-shell">
      <main className="main-pane">
        <header className="topbar">
          <div className="brand"><BookOpen size={19} /><strong>JMComic 下载器</strong></div>
          <nav className="topbar-nav" aria-label="主导航">
            <button className={page === 'download' ? 'active' : ''} onClick={() => setPage('download')}><Download size={15} />下载</button>
            <button className={page === 'about' ? 'active' : ''} onClick={() => setPage('about')}><Info size={15} />开发者</button>
          </nav>
        </header>

        {page === 'about' ? <AboutPage /> : <div className="content">
          <section className="page-heading"><h1>下载漫画</h1></section>

          <section className="search-card" aria-label="查询漫画">
            <div className="search-leading"><Search size={19} /></div>
            <label className="sr-only" htmlFor="jm-input">JM 号或漫画链接</label>
            <input
              id="jm-input"
              value={input}
              onChange={(event) => setInput(event.target.value)}
              onKeyDown={(event) => event.key === 'Enter' && void handleLookup()}
              placeholder="输入 JM 号或粘贴漫画链接"
              spellCheck={false}
            />
            <kbd>↵</kbd>
            <button className="search-button" onClick={() => void handleLookup()} disabled={isQueryLoading}>
              {isQueryLoading ? <LoaderCircle size={16} className="spin" /> : <span>查询漫画</span>}
              {!isQueryLoading && <ArrowRight size={16} />}
            </button>
          </section>

          {error && <div className="notice error-notice"><CircleAlert size={17} /><span>{error}</span><button onClick={() => setError(null)} aria-label="关闭"><X size={15} /></button></div>}

          <div className="section-heading">
            <div><h2>作品信息</h2></div>
            {album && <span className="status-pill"><span />已找到作品</span>}
          </div>

          {isQueryLoading && !album ? <AlbumSkeleton /> : album ? (
            <section className="album-card">
              <div className="cover-wrap">
                {album.coverUrl && !coverFailed ? (
                  <img className="cover-image" src={album.coverUrl} alt={`${album.title} 封面`} onError={() => setCoverFailed(true)} />
                ) : (
                  <div className="cover-placeholder"><BookOpen size={30} strokeWidth={1.5} /></div>
                )}
                <span className="cover-label">JM {album.id}</span>
              </div>
              <div className="album-details">
                <div className="album-title-row">
                  <div>
                    <div className="album-kicker">漫画作品 <span>/</span> {album.id}</div>
                    <h3>{album.title}</h3>
                  </div>
                </div>
                <div className="album-facts">
                  <div><span>作品 ID</span><strong>{album.id}</strong></div>
                  <div><span>章节</span><strong>{album.chapters.length}<small> 章</small></strong></div>
                  <div><span>总页数</span><strong className="fact-value">{album.totalPages !== undefined ? `${album.totalPages} 页` : album.chapters.every((chapter) => chapter.pageCount !== undefined) ? `${album.chapters.reduce((sum, chapter) => sum + (chapter.pageCount ?? 0), 0)} 页` : '暂不可用'}</strong></div>
                </div>
              </div>
            </section>
          ) : (
            <section className="empty-card"><div className="empty-icon"><BookOpen size={21} /></div><strong>查询作品</strong><span>输入 JM 号或漫画链接以查看作品详情</span></section>
          )}

          {album && <>
            <div className="section-heading chapter-heading">
              <div><h2>选择章节</h2><span className="heading-count">{selected.length} / {album.chapters.length} 已选</span></div>
              <button className="text-button" onClick={() => setSelected(selected.length === album.chapters.length ? [] : album.chapters.map((chapter) => chapter.id))}>
                <CheckCheck size={15} />{selected.length === album.chapters.length ? '取消全选' : '全选章节'}
              </button>
            </div>
            <section className="chapter-list">
              {visibleChapters.map((chapter) => {
                const checked = selected.includes(chapter.id)
                return (
                  <button key={chapter.id} className={`chapter-row${checked ? ' selected' : ''}`} onClick={() => toggleChapter(chapter.id)}>
                    <span className={`checkbox${checked ? ' checked' : ''}`}>{checked && <Check size={13} strokeWidth={3} />}</span>
                    <span className="chapter-number">{String(chapter.index).padStart(2, '0')}</span>
                    <span className="chapter-title">{chapter.name}</span>
                    <span className={`chapter-pages${chapter.pageCount === undefined ? ' unavailable' : ''}`}>
                      {chapter.pageCount === undefined ? '页数暂不可用' : <><ImageIcon size={14} />{chapter.pageCount} 页</>}
                    </span>
                    <span className="chapter-id">{chapter.id}</span>
                  </button>
                )
              })}
              {album.chapters.length > 4 && <button className="show-more" onClick={() => setShowAll(!showAll)}>{showAll ? '收起章节' : `展开全部 ${album.chapters.length} 章`}<ChevronDown size={15} className={showAll ? 'rotated' : ''} /></button>}
            </section>

            <div className="section-heading export-heading">
              <div><h2>导出设置</h2></div>
            </div>
            <section className="export-card">
              <div className="export-main">
                <div className="format-group">
                  <span className="field-label">保存格式</span>
                  <div className="format-options">
                    {formats.map(({ id, label, description, icon: Icon }) => (
                      <button key={id} className={`format-option${format === id ? ' active' : ''}`} onClick={() => setFormat(id)}>
                        <span className="format-icon"><Icon size={18} /></span>
                        <span className="format-text"><strong>{label}</strong><small>{description}</small></span>
                        {format === id && <span className="format-check"><Check size={11} /></span>}
                      </button>
                    ))}
                  </div>
                </div>
                <div className="folder-group">
                  <span className="field-label">保存位置</span>
                  <button className="folder-picker" onClick={() => void handleChooseFolder()} disabled={/android/i.test(navigator.userAgent)}>
                    <Folder size={17} /><span>{outputDir}</span><ExternalLink size={14} className="folder-open" />
                  </button>
                  <span className="folder-note">保存到所选文件夹</span>
                </div>
              </div>
              <div className="export-footer">
                <div className="selection-summary"><span className="summary-icon"><BookOpen size={16} /></span><span>已选 <strong>{selected.length} 章</strong><i>·</i>{selectedPages === null ? '页数暂不可用' : <> <strong>{selectedPages} 页</strong></>}</span></div>
                <button className="download-button" onClick={() => void handleDownload()} disabled={selected.length === 0 || isDownloading}>
                  {isDownloading ? <LoaderCircle size={17} className="spin" /> : complete ? <Check size={17} /> : <Download size={17} />}
                  <span>{isDownloading ? '正在下载' : complete ? '再次下载' : `开始下载 ${selected.length > 0 ? `· ${selected.length} 章` : ''}`}</span>
                  {!isDownloading && <ArrowRight size={16} />}
                </button>
              </div>
            </section>

            {(isDownloading || result) && <section className={`progress-card${complete ? ' progress-complete' : ''}`}>
              <div className="progress-icon">{complete ? <Check size={17} /> : <LoaderCircle size={17} className="spin" />}</div>
              <div className="progress-content">
                <div className="progress-topline"><strong>{complete ? '下载已完成' : '正在下载漫画'}</strong><span>{percent}%</span></div>
                <div className="progress-track"><span style={{ width: `${percent}%` }} /></div>
                <div className="progress-bottomline"><span>{progress?.message ?? '正在准备下载任务'}</span><span>{progress && progress.total > 0 ? `${progress.current} / ${progress.total} 页` : '正在统计页数'}</span></div>
                {result && <div className="result-path"><CheckCheck size={14} /><span>{result}{resultPath ? ` · ${resultPath}` : ''}</span>{resultPath && !/Android/i.test(navigator.userAgent) && <button className="open-folder-button" onClick={() => void handleOpenOutputFolder()}><FolderOpen size={14} />打开文件夹</button>}</div>}
              </div>
            </section>}
          </>}
        </div>}
      </main>
    </div>
  )
}

function AlbumSkeleton() {
  return <div className="album-skeleton"><div className="skeleton-cover" /><div className="skeleton-copy"><i /><i /><i /><i /></div></div>
}

export default App
