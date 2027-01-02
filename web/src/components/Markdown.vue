<script lang="ts">
import { Marked } from 'marked'
import DOMPurify from 'dompurify'
import hljs from 'highlight.js/lib/common'

// 渲染器配置共享，分词结果和已清洗的 HTML 只留在各自消息中。
function escape(s: string) {
  return s.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;')
}
const parser = new Marked({
  gfm: true,
  renderer: {
    html(token) { return escape(token.text) },
    image(token) { return escape(token.text || '图片') },
    link(token) {
      const title = this.parser.parseInline(token.tokens)
      if (!/^https?:\/\//i.test(token.href)) return title
      return `<a href="${escape(token.href)}" target="_blank" rel="noopener noreferrer">${title}</a>`
    },
    code({ text, lang }) {
      const language = (lang || '').split(/\s/)[0]
      const value = language && hljs.getLanguage(language) && text.length < 64_000
        ? hljs.highlight(text, { language, ignoreIllegals: true }).value : escape(text)
      return `<div class="snippet"><div class="language">${escape(language || 'text')}<button type="button" class="copy-code">复制</button></div><pre><code>${value}</code></pre></div>`
    },
  },
})
type Block = { start: number; type: string; raw: string; html: string }
type Rendered = { source: string; blocks: Block[]; links: string; incremental: boolean }
</script>
<script setup lang="ts">
import { computed } from 'vue'
import { useCopyFeedback } from './useCopyFeedback'

const props = defineProps<{ text: string }>()
const rendered = computed<Rendered>(previous => {
  const source = props.text.replace(/\r\n?/g, '\n')
  try {
    // 追加时只对尾部重新分词，向前多看一块以处理列表续写、表头和 Setext 标题。
    const old = previous?.blocks || []
    let keep = previous?.incremental && source.startsWith(previous.source) ? Math.max(0, old.length - 2) : 0
    let start = keep ? old[keep].start : 0
    let tokens = parser.lexer(source.slice(start))
    // 引用定义可以改变前文链接的含义，需要让 Marked 在同一个文档中解析。
    if (start && Object.keys(tokens.links).length) {
      keep = start = 0
      tokens = parser.lexer(source)
    }
    const links = JSON.stringify(tokens.links)
    let incremental = !Object.keys(tokens.links).length
    const blocks = old.slice(0, keep)
    for (const token of tokens) {
      const { type, raw } = token
      if (!source.startsWith(raw, start)) incremental = false
      if (type !== 'space' && type !== 'def') {
        const cached = old[blocks.length]
        if (cached?.start === start && cached.type === type && cached.raw === raw && previous?.links === links) {
          blocks.push(cached)
        } else {
          const html = DOMPurify.sanitize(parser.parser([token]), {
            ADD_ATTR: ['target'], FORBID_TAGS: ['img','style','script','svg','iframe','object','video','audio','form'],
            FORBID_ATTR: ['style', 'id', 'name'],
          })
          blocks.push({ start, type, raw, html })
        }
      }
      start += raw.length
    }
    return { source, blocks, links, incremental: incremental && start === source.length }
  } catch {
    return { source, blocks: [{ start: 0, type: 'fallback', raw: source, html: '<pre>' + escape(source) + '</pre>' }], links: '', incremental: false }
  }
})
const copy = useCopyFeedback()
function clicked(event: MouseEvent) {
  const button = (event.target as HTMLElement)?.closest<HTMLButtonElement>('.copy-code')
  const snippet = button?.closest('.snippet')?.querySelector('pre')?.textContent
  if (button && snippet != null) copy(snippet, copied => {
    button.textContent = copied ? '已复制 ✓' : '复制'
    button.classList.toggle('success', copied)
  })
}
</script>
<template>
  <div class="prose" @click="clicked">
    <div v-for="block in rendered.blocks" :key="block.start" v-memo="[block.html]" class="prose-block" v-html="block.html" />
  </div>
</template>
<style>
.prose { line-height: 1.78; font-size: var(--reading); overflow-wrap: anywhere; min-width: 0; }
.prose-block { display: contents; }
.prose-block:first-child > :first-child { margin-top: 0; }
.prose-block:last-child > :last-child { margin-bottom: 0; }
.prose p, .prose ul, .prose ol, .prose blockquote, .prose .snippet { margin: .7em 0; }
.prose h1, .prose h2, .prose h3, .prose h4 { margin: 1.2em 0 .65em; line-height: 1.46; }
.prose h1 { font-size: 1.35em; }
.prose h2 { font-size: 1.22em; }
.prose h3 { font-size: 1.1em; }
.prose ul, .prose ol { padding-left: 1.55em; }
.prose li { margin: .25em 0; }
.prose blockquote { border-left: 3px solid var(--border); padding-left: .9em; color: var(--muted); }
.prose table { display: block; border-collapse: collapse; max-width: 100%; overflow-x: auto; }
.prose th, .prose td { border: 1px solid var(--border); padding: .4em .75em; min-width: 78px; }
.prose th { background: var(--panel); text-align: left; }
.prose hr { margin-block: 16px; border: 0; border-top: 1px solid var(--border); }
.prose code { background: var(--hover); border-radius: 4px; padding: .12em .3em; font-size: .91em; }
.prose .snippet { border-radius: 10px; border: 1px solid var(--border); background: var(--panel); overflow: hidden; }
.prose .language { display: flex; justify-content: space-between; align-items: center; color: var(--muted); font-size: 12px; padding: 5px 12px; border-bottom: 1px solid var(--border); }
.prose .copy-code { padding: 1px 6px; }
.prose .copy-code:hover { background: var(--hover); }
.prose .copy-code:hover:not(.success) { color: var(--text); }
.prose pre { overflow: auto; padding: 12px; line-height: 1.58; tab-size: 4; }
.prose pre code { background: none; padding: 0; }
.prose .hljs-string, .prose .hljs-title, .prose .hljs-addition { color: var(--success); }
.prose .hljs-attr, .prose .hljs-number { color: var(--warning); }
.prose .hljs-keyword, .prose .hljs-type, .prose .hljs-selector-class { color: var(--accent); }
.prose .hljs-comment, .prose .hljs-meta { color: var(--subtle); }
.prose .hljs-deletion { color: var(--danger); }
</style>
