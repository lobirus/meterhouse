<script setup lang="ts">
import type { Setup } from '../agents'
import Copy from './Copy.vue'

/** Text to add to a file, or commands to run. */
defineProps<{ setup: Setup }>()
</script>

<template>
  <div class="setup">
    <p class="quiet"><template v-if="setup.file">Add to <code>{{ setup.file }}</code></template><template v-else>Run in a terminal</template></p>
    <Copy :text="setup.code" />
  </div>
</template>

<style scoped>
.setup { display: grid; gap: 8px; }
</style>
