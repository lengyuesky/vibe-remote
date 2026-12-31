export interface Project {
  path: string
  name: string
  trusted: boolean
  missing: boolean
}

export interface WorkspaceDoc {
  path: string
  name: string
  kind: 'file' | 'diff'
  project: string
  staged?: boolean
  file?: string
  line?: number
}

export interface Entry {
  name: string
  path: string
  dir: boolean
  link: boolean
}

export interface Listing {
  path: string
  parent: string | null
  entries: Entry[]
  total: number
}

export interface Hit {
  path: string
  name: string
  relative: string
  line?: number
  preview?: string
}

export interface Search {
  hits: Hit[]
  truncated: boolean
}
