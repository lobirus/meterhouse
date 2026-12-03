<script setup lang="ts">
import { ref } from 'vue'
import ProviderTable from '../ui/ProviderTable.vue'

const table = ref<{ add: () => void }>()
</script>

<template>
  <div class="head">
    <div>
      <h1>Providers</h1>
      <p>Where your models come from. Keys stay here and are never shown again.</p>
    </div>
    <button class="button main" @click="table?.add()">Add your own server</button>
  </div>
  <ProviderTable ref="table" />
</template>
