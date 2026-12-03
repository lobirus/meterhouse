<script setup lang="ts">
import { Bookmark, Trash2 } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { notify, state, type View } from '../state'
import Menu from './Menu.vue'

/** Saved views keep the filters of a page together with the columns and sorting of its grid. */
const props = defineProps<{ name: string; grid?: string }>()
const grid = () => props.grid ?? props.name
const route = useRoute()
const router = useRouter()
const title = ref('')
const views = computed(() => state.preferences.views?.[props.name] ?? [])
const change = (list: View[]) => ((state.preferences.views ??= {})[props.name] = list)

function save() {
  const arrangement = JSON.parse(JSON.stringify(state.preferences.grids?.[grid()] ?? {}))
  change([...views.value.filter((v) => v.name !== title.value), { name: title.value, address: route.fullPath, grid: grid(), arrangement }])
  notify(`Saved the view ${title.value}`)
  title.value = ''
}
function open(view: View) {
  ;(state.preferences.grids ??= {})[view.grid] = JSON.parse(JSON.stringify(view.arrangement))
  router.push(view.address)
}
</script>

<template>
  <Menu title="Saved views" right>
    <template #button><Bookmark :size="15" />Views</template>
    <template #default="{ close }">
      <div v-for="v in views" :key="v.name" class="view">
        <button type="button" class="item" :aria-current="v.address === route.fullPath" @click="open(v); close()"><span>{{ v.name }}</span></button>
        <button type="button" class="icon" :aria-label="`Delete ${v.name}`" title="Delete" @click="change(views.filter((x) => x !== v))"><Trash2 :size="14" /></button>
      </div>
      <form @submit.prevent="save(); close()">
        <label class="field"><span>Save what you see now</span><input v-model.trim="title" placeholder="Costly requests this week" required maxlength="60" /></label>
        <button class="button main">Save view</button>
      </form>
    </template>
  </Menu>
</template>

<style scoped>
.view { display: flex; align-items: center; }
form { display: grid; gap: 8px; padding: 8px; }
.view + form { margin-top: 6px; border-top: 1px solid var(--line); }
</style>
