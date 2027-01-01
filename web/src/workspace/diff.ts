type DiffPair = { before?: string; after?: string }

// 仅拆分普通双向差异的区块，文件头、二进制提示和合并冲突等原文跨两列展示。
export function splitDiff(lines: string[]): (string | DiffPair)[] {
  const rows: (string | DiffPair)[] = []
  let inHunk = false
  let removed: DiffPair[] = []
  let added = 0
  for (let i = 0; i < lines.length; i++) {
    let line = lines[i]
    // Git 将末尾缺失换行的标记放在对应内容行之后，标记不应打断旧行和新行的配对。
    if (inHunk && /^[ +-]/.test(line) && lines[i + 1]?.startsWith('\\ ')) line += '\n' + lines[++i]
    if (inHunk && line.startsWith('+')) {
      if (added < removed.length) removed[added].after = line
      else rows.push({ after: line })
      added++
      continue
    }
    if (inHunk && line.startsWith('-')) {
      if (added) { removed = []; added = 0 }
      const pair = { before: line }
      removed.push(pair)
      rows.push(pair)
      continue
    }
    removed = []
    added = 0
    if (inHunk && line.startsWith(' ')) rows.push({ before: line, after: line })
    else {
      if (!line.startsWith('\\')) inHunk = line.startsWith('@@ ')
      rows.push(line)
    }
  }
  return rows
}
