<script setup lang="ts">
import MarkdownIt from 'markdown-it'
import { computed } from 'vue'

// `html: false` escapes raw HTML and markdown-it rejects javascript:/data: links, so the
// output is safe for v-html.
const md = new MarkdownIt({ html: false, linkify: true, breaks: true })
const defaultLink = md.renderer.rules.link_open ?? ((t, i, o, _e, self) => self.renderToken(t, i, o))
md.renderer.rules.link_open = (tokens, idx, options, env, self) => {
  tokens[idx]?.attrSet('target', '_blank')
  tokens[idx]?.attrSet('rel', 'noopener noreferrer nofollow')
  return defaultLink(tokens, idx, options, env, self)
}

const props = defineProps<{ source: string }>()
const html = computed(() => md.render(props.source))
</script>

<template>
  <!-- eslint-disable-next-line vue/no-v-html -->
  <div class="prose-note" v-html="html" />
</template>
