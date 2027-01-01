export const toolOptions = {
  terminalCursor: ['block', 'bar', 'underline'],
  gitDiff: ['unified', 'split'],
  gitRefresh: ['auto', 'manual'],
} as const

export const toolLimits = {
  terminal: [10, 24],
  terminalScrollback: [0, 50000],
  editorSize: [10, 24],
  editorIndent: [1, 8],
} satisfies Record<string, [number, number]>

// xterm 将字体名拼入样式表。CSS.supports 单独使用时会补全未闭合的引号或注释。
export function validTerminalFamily(value: string) {
  if (value.length > 120 || /[\u0000-\u001f\u007f;{}\\]/.test(value)) return false
  return !value.trim() || (CSS.supports('font-family', value) && /^(?:"[^"]*"|'[^']*'|[^"'()/])+$/.test(value))
}

export const toolDefaults = {
  terminal: 14,
  terminalFamily: '',
  terminalCursor: 'block' as typeof toolOptions.terminalCursor[number],
  terminalBlink: true,
  terminalScrollback: 6000,
  terminalCopy: false,
  terminalPaste: false,
  editorSize: 14,
  editorWrap: false,
  editorIndent: 2,
  editorLines: true,
  gitDiff: 'unified' as typeof toolOptions.gitDiff[number],
  gitWrap: false,
  gitRefresh: 'auto' as typeof toolOptions.gitRefresh[number],
  gitConfirmStage: false,
}

export const toolSections = {
  terminal: ['terminal', 'terminalFamily', 'terminalCursor', 'terminalBlink', 'terminalScrollback', 'terminalCopy', 'terminalPaste'],
  editor: ['editorSize', 'editorWrap', 'editorIndent', 'editorLines'],
  git: ['gitDiff', 'gitWrap', 'gitRefresh', 'gitConfirmStage'],
} as const satisfies Record<string, readonly (keyof typeof toolDefaults)[]>

export const toolAccountKeys = ['editorWrap', 'editorIndent', 'editorLines', ...toolSections.git] as const
