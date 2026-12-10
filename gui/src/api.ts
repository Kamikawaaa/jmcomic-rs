import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'

export type DownloadFormat = 'images' | 'zip' | 'pdf'

export interface Chapter {
  id: string
  index: number
  name: string
  pageCount?: number
}

export interface Album {
  id: string
  title: string
  coverUrl?: string
  totalPages?: number
  downloadTarget: string
  chapters: Chapter[]
}

export interface DownloadRequest {
  target: string
  chapters?: string[]
  format: DownloadFormat
  outputDir: string
}

export interface DownloadProgress {
  current: number
  total: number
  message: string
  state: 'running' | 'complete'
}

export interface DownloadResult {
  outputPath: string
  imageCount: number
}

interface BackendAlbum {
  id: string
  name: string
  cover_url: string | null
  total_pages: number | null
  chapters: Array<{
    id: string
    index: number
    name: string
    pages: number | null
  }>
}

interface BackendProgress {
  message: string
  completed: number
  total: number
}

interface BackendDownloadResult {
  image_count: number
  output_path: string
}

const isTauri = () => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

export function errorMessage(cause: unknown, fallback: string): string {
  if (cause instanceof Error && cause.message.trim()) return cause.message
  if (typeof cause === 'string' && cause.trim()) return cause
  if (
    typeof cause === 'object' &&
    cause !== null &&
    'message' in cause &&
    typeof cause.message === 'string' &&
    cause.message.trim()
  ) {
    return cause.message
  }
  return fallback
}

export async function lookupAlbum(target: string): Promise<Album> {
  if (!isTauri()) {
    throw new Error('请在 JMComic 下载器应用中查询作品')
  }

  const result = await invoke<BackendAlbum>('lookup_album', { target })
  return {
    id: result.id,
    title: result.name,
    coverUrl: result.cover_url ?? undefined,
    totalPages: result.total_pages ?? undefined,
    downloadTarget: target,
    chapters: result.chapters.map((chapter) => ({
      id: chapter.id,
      index: chapter.index,
      name: chapter.name,
      pageCount: chapter.pages ?? undefined,
    })),
  }
}

export async function openOutputFolder(outputPath: string): Promise<void> {
  if (!isTauri()) {
    throw new Error('打开文件夹仅在桌面应用中可用')
  }
  await invoke('open_output_folder', { outputPath })
}

export async function chooseOutputDirectory(current?: string): Promise<string | null> {
  if (isAndroid()) return null
  if (!isTauri()) {
    throw new Error('文件夹选择仅在桌面应用中可用')
  }
  return invoke<string | null>('pick_output_dir', { current })
}

export async function getDefaultOutputDirectory(): Promise<string> {
  if (!isTauri()) return '应用默认目录'
  return invoke<string>('get_default_output_dir')
}

export async function startDownload(
  request: DownloadRequest,
  onProgress: (progress: DownloadProgress) => void,
): Promise<DownloadResult> {
  if (!isTauri()) {
    throw new Error('请在 JMComic 下载器应用中开始下载')
  }

  const unlisten: UnlistenFn = await listen<BackendProgress>('download-progress', (event) => {
    const progress = event.payload
    onProgress({
      current: progress.completed,
      total: progress.total,
      message: progress.message,
      state: 'running',
    })
  })

  try {
    const result = await invoke<BackendDownloadResult>('download_album', {
      target: request.target,
      chapters: request.chapters ?? null,
      format: request.format,
      outputDir: request.outputDir,
    })
    onProgress({
      current: result.image_count,
      total: result.image_count,
      message: '下载完成',
      state: 'complete',
    })
    return {
      imageCount: result.image_count,
      outputPath: result.output_path,
    }
  } finally {
    unlisten()
  }
}

function isAndroid() {
  return typeof navigator !== 'undefined' && /android/i.test(navigator.userAgent)
}
