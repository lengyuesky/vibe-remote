type Part = { text: string; changed: boolean }
type Line = {
  kind: 'removed' | 'added' | 'context'
  old?: number
  next?: number
  text: string
  parts?: Part[]
  marker?: string
}
type Row = { full: string; kind: string; hunk?: number } | { cells: (Line | undefined)[] }

// 按 Unicode 码点比较，不把代理对拆成两段。先剥离公共前后缀，再用最长公共子序列找出中间的多处修改。
function highlight(before: Line, after: Line, budget: number) {
  const a = Array.from(before.text.slice(1))
  const b = Array.from(after.text.slice(1))
  let start = 0, endA = a.length, endB = b.length
  while (start < endA && start < endB && a[start] === b[start]) start++
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB-- }
  if (start === endA && start === endB) return 0
  const prefix = a.slice(0, start).join('')
  const left = before.parts = [{ text: '-' + prefix, changed: false }]
  const right = after.parts = [{ text: '+' + prefix, changed: false }]
  function append(parts: Part[], text: string, changed: boolean) {
    if (!text) return
    const last = parts[parts.length - 1]
    if (last.changed === changed) last.text += text
    else parts.push({ text, changed })
  }

  const m = endA - start, n = endB - start
  const stride = n + 1
  const cost = (m + 1) * stride
  // 限制单行和整份补丁的计算量；超出预算仍标出前后缀之间的改动。
  let used = 0
  if (m && n && cost <= Math.min(65536, budget)) {
    const lengths = new Uint16Array(cost)
    used = cost
    for (let i = m - 1; i >= 0; i--) {
      for (let j = n - 1; j >= 0; j--) {
        const k = i * stride + j
        lengths[k] = a[start + i] === b[start + j] ? 1 + lengths[k + stride + 1] : Math.max(lengths[k + stride], lengths[k + 1])
      }
    }
    let i = 0, j = 0
    while (i < m || j < n) {
      const k = i * stride + j
      if (i < m && j < n && a[start + i] === b[start + j]) {
        append(left, a[start + i++], false)
        append(right, b[start + j++], false)
      } else if (j === n || (i < m && lengths[k + stride] >= lengths[k + 1])) append(left, a[start + i++], true)
      else append(right, b[start + j++], true)
    }
  } else {
    append(left, a.slice(start, endA).join(''), true)
    append(right, b.slice(start, endB).join(''), true)
  }
  const suffix = a.slice(endA).join('')
  append(left, suffix, false)
  append(right, suffix, false)
  return used
}

export function parseDiff(text: string) {
  const unified: Row[] = [], split: Row[] = []
  const hunks: number[] = []
  const lines = text.split('\n')
  let old = 0, next = 0, oldLeft = 0, nextLeft = 0, maxLine = 0
  let budget = 2_000_000
  const removed: Line[] = [], added: Line[] = []
  function flush() {
    for (let i = 0; i < Math.max(removed.length, added.length); i++) {
      const left = removed[i], right = added[i]
      if (left && right) budget -= highlight(left, right, budget)
      split.push({ cells: [left, right] })
    }
    removed.length = added.length = 0
  }
  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i], sign = raw[0]
    // 以区块声明的行数区分文件头和恰好以 --- / +++ 开头的内容。
    const content = (sign === '-' && oldLeft > 0) || (sign === '+' && nextLeft > 0)
      || (sign === ' ' && oldLeft > 0 && nextLeft > 0)
    if (!content) {
      flush()
      oldLeft = nextLeft = 0
      const header = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@/.exec(raw)
      const row: Row = { full: raw, kind: /^(---|\+\+\+) /.test(raw) ? 'filename' : '' }
      if (header) {
        old = Number(header[1]); oldLeft = Number(header[2] ?? 1)
        next = Number(header[3]); nextLeft = Number(header[4] ?? 1)
        row.kind = 'hunk'
        row.hunk = hunks.length
        hunks.push(next)
      }
      // 文件头、二进制提示和合并差异保持原文，跨两栏显示。
      unified.push(row)
      split.push(row)
      continue
    }
    const line: Line = { text: raw, kind: sign === '-' ? 'removed' : sign === '+' ? 'added' : 'context' }
    if (sign !== '+') { line.old = old++; oldLeft-- }
    if (sign !== '-') { line.next = next++; nextLeft-- }
    maxLine = Math.max(maxLine, line.old ?? 0, line.next ?? 0)
    // 缺失换行的标记附在原行上，不计行号，也不打断配对。
    if (lines[i + 1]?.startsWith('\\ ')) line.marker = lines[++i]
    unified.push({ cells: [line] })
    if (sign === '-') {
      if (added.length) flush()
      removed.push(line)
    } else if (sign === '+') added.push(line)
    else {
      flush()
      split.push({ cells: [line, line] })
    }
  }
  flush()
  return { unified, split, hunks, digits: Math.max(2, String(maxLine).length) }
}
