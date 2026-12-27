<script lang="ts">
  import { COLUMNS, PATH, ROWS } from '../lib/slice'

  let { width = 34 }: { width?: number } = $props()
</script>

<!-- Small enough that the dots merge into solid shapes. -->
<svg {width} viewBox="0 0 {COLUMNS} {ROWS}" aria-hidden="true">
  <path d={PATH} fill="none" stroke="var(--juice)" stroke-width="1.5" stroke-linecap="round" />
</svg>

<style>
  svg {
    display: block;
    flex: none;
  }
</style>
