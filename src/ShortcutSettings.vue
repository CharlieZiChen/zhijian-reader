<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import Icon from './Icon.vue'
import {
  copyShortcutSettings,
  defaultShortcutSettings,
  sameShortcut,
  shortcutActions,
  shortcutBindingFromEvent,
  shortcutLabel,
  shortcutNames,
  temporaryHideDuration,
  type ShortcutAction,
  type ShortcutBinding,
  type ShortcutSettingsData,
} from './shortcuts'

const props = defineProps<{
  settings: ShortcutSettingsData
  saving?: boolean
  error?: string
}>()
const emit = defineEmits<{
  save: [settings: ShortcutSettingsData]
  close: []
}>()

const dialog = ref<HTMLDialogElement | null>(null)
const closeButton = ref<HTMLButtonElement | null>(null)
const singleKeyDialog = ref<HTMLDialogElement | null>(null)
const cancelSingleKeyButton = ref<HTMLButtonElement | null>(null)
const draft = ref(copyShortcutSettings(props.settings))
const seconds = ref<number | string>(props.settings.temporaryHideSeconds)
const recording = ref<ShortcutAction | null>(null)
const pendingSingleKey = ref<{ action: ShortcutAction; binding: ShortcutBinding } | null>(null)
const feedback = ref('')
const hideActions = ['temporaryHide', 'togglePermanentHide'] as const
const otherActions = shortcutActions.filter(action => !hideActions.some(hideAction => hideAction === action))
const shortcutGroups = [
  { id: 'shortcut-hide-heading', label: '摸鱼模式隐藏', actions: hideActions, showDuration: true },
  { id: 'shortcut-general-heading', label: '常用快捷键', actions: otherActions, showDuration: false },
]
const modifierOnly = /^(?:Alt|Control|Meta|Shift)(?:Left|Right)$/
let activation: Promise<void> | undefined
let recordingButton: HTMLButtonElement | null = null

const durationValid = computed(() => {
  const value = Number(seconds.value)
  return Number.isInteger(value) && value >= temporaryHideDuration.min && value <= temporaryHideDuration.max
})

async function setNativeEditorActive(active: boolean) {
  if (!('__TAURI_INTERNALS__' in window)) return
  try {
    await invoke('set_shortcut_editor_active', { active })
  } catch (error) {
    console.warn('无法切换快捷键录入状态', error)
  }
}

onMounted(() => {
  window.addEventListener('keydown', onRecordingKeydown, true)
  activation = setNativeEditorActive(true)
  void activation.then(() => {
    dialog.value?.showModal()
    closeButton.value?.focus()
  })
})

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onRecordingKeydown, true)
  if (singleKeyDialog.value?.open) singleKeyDialog.value.close()
  if (dialog.value?.open) dialog.value.close()
  void activation?.then(() => setNativeEditorActive(false))
})

function stopRecording() {
  recordingButton = null
  recording.value = null
  feedback.value = ''
}

function recordShortcut(action: ShortcutAction, event: MouseEvent) {
  if (recording.value === action) {
    stopRecording()
    return
  }
  recordingButton = event.currentTarget as HTMLButtonElement
  recording.value = action
  feedback.value = ''
  recordingButton.focus({ preventScroll: true })
}

function onRecordingKeydown(event: KeyboardEvent) {
  const action = recording.value
  if (!action || !dialog.value?.open || pendingSingleKey.value || props.saving || event.isComposing) return
  // macOS WebKit can target the page instead of the clicked recording button.
  const target = event.target
  if (target !== recordingButton && target !== document.body && target !== document.documentElement) return
  event.preventDefault()
  event.stopPropagation()
  if (event.repeat || modifierOnly.test(event.code)) return
  const binding = shortcutBindingFromEvent(event)
  if (!binding) {
    feedback.value = '请按一个键，或按一个修饰键和另一个键。'
    return
  }
  const conflict = shortcutActions.find(other => other !== action && sameShortcut(draft.value.shortcuts[other], binding))
  if (conflict) {
    feedback.value = `${shortcutLabel(binding)} 已用于「${shortcutNames[conflict]}」。`
    return
  }
  if (!binding.modifier) {
    pendingSingleKey.value = { action, binding }
    stopRecording()
    void nextTick(() => {
      singleKeyDialog.value?.showModal()
      cancelSingleKeyButton.value?.focus()
    })
    return
  }
  draft.value.shortcuts[action] = binding
  stopRecording()
}

function finishSingleKey(confirmed: boolean) {
  const candidate = pendingSingleKey.value
  if (candidate && confirmed) draft.value.shortcuts[candidate.action] = candidate.binding
  singleKeyDialog.value?.close()
  pendingSingleKey.value = null
}

function ignoreConfirmationRepeat(event: KeyboardEvent) {
  if (event.repeat) event.preventDefault()
}

function dismiss() {
  if (props.saving) return
  if (recording.value) stopRecording()
  else emit('close')
}

function restoreDefaults() {
  draft.value = defaultShortcutSettings()
  seconds.value = draft.value.temporaryHideSeconds
  stopRecording()
}

function save() {
  if (!durationValid.value || props.saving || recording.value || pendingSingleKey.value) return
  const settings = copyShortcutSettings(draft.value)
  settings.temporaryHideSeconds = Number(seconds.value)
  emit('save', settings)
}
</script>

<template>
  <dialog ref="dialog" class="shortcut-settings" aria-labelledby="shortcut-settings-title"
    aria-describedby="shortcut-settings-help" @cancel.prevent="dismiss"
    @click.self="dismiss">
    <form class="shortcut-form" @submit.prevent="save">
      <header class="shortcut-header">
        <div>
          <h2 id="shortcut-settings-title">快捷键设置</h2>
          <p id="shortcut-settings-help">点选一项后录入单键或组合键。单键需确认，点按同一项可取消录入。</p>
        </div>
        <button ref="closeButton" type="button" class="icon-button" aria-label="关闭快捷键设置" :disabled="saving"
          @click="emit('close')"><Icon name="close" :size="18" /></button>
      </header>

      <div class="shortcut-scroll">
        <section v-for="group in shortcutGroups" :key="group.id" :aria-labelledby="group.id">
          <h3 :id="group.id">{{ group.label }}</h3>
          <p v-if="group.showDuration" class="scope-note">摸鱼模式下，即使其他窗口在前台，也可以使用这两个快捷键。</p>
          <ul class="shortcut-list">
            <li v-for="action in group.actions" :key="action" class="shortcut-row">
              <span>{{ shortcutNames[action] }}</span>
              <button type="button" class="binding-button" :aria-pressed="recording === action"
                :aria-label="`${shortcutNames[action]}，当前为 ${shortcutLabel(draft.shortcuts[action])}`"
                :disabled="saving" @click="recordShortcut(action, $event)">
                <span v-if="recording === action">按下快捷键</span>
                <kbd v-else>{{ shortcutLabel(draft.shortcuts[action]) }}</kbd>
              </button>
            </li>
            <li v-if="group.showDuration" class="shortcut-row">
              <label for="shortcut-hide-duration">临时隐藏时长</label>
              <div class="duration-control">
                <input id="shortcut-hide-duration" v-model.number="seconds" type="number" :min="temporaryHideDuration.min"
                  :max="temporaryHideDuration.max" step="1" required inputmode="numeric" :disabled="saving"
                  :aria-invalid="!durationValid" :aria-describedby="durationValid ? undefined : 'shortcut-duration-error'" />
                <span>秒</span>
              </div>
            </li>
          </ul>
          <p v-if="group.showDuration && !durationValid" id="shortcut-duration-error" class="shortcut-error">
            输入 {{ temporaryHideDuration.min }} 到 {{ temporaryHideDuration.max }} 秒之间的整数。
          </p>
        </section>
      </div>

      <footer class="shortcut-footer">
        <div v-if="feedback || error" class="shortcut-error" role="status">{{ feedback || error }}</div>
        <div class="shortcut-actions">
          <button type="button" class="secondary-button" :disabled="saving" @click="restoreDefaults">恢复默认</button>
          <button type="button" class="secondary-button" :disabled="saving" @click="emit('close')">取消</button>
          <button type="submit" class="primary-button" :disabled="saving || !durationValid || !!recording || !!pendingSingleKey">
            {{ saving ? '正在保存' : '保存设置' }}
          </button>
        </div>
      </footer>
    </form>
  </dialog>
  <dialog ref="singleKeyDialog" class="shortcut-settings single-key-dialog" aria-labelledby="single-key-title"
    aria-describedby="single-key-description" @cancel.prevent="finishSingleKey(false)"
    @keydown.capture="ignoreConfirmationRepeat">
    <h2 id="single-key-title">使用单键快捷键？</h2>
    <p v-if="pendingSingleKey" id="single-key-description">
      单独按 <kbd>{{ shortcutLabel(pendingSingleKey.binding) }}</kbd> 会触发「{{ shortcutNames[pendingSingleKey.action] }}」。
      {{ hideActions.some(action => action === pendingSingleKey?.action)
        ? '摸鱼模式开启时，在其他应用中按这个键也会触发，可能影响输入。'
        : '在纸间书架中按这个键时，可能会误触。' }}
    </p>
    <div class="single-key-actions">
      <button ref="cancelSingleKeyButton" type="button" class="secondary-button" @click="finishSingleKey(false)">取消</button>
      <button type="button" class="primary-button" @click="finishSingleKey(true)">确认使用单键</button>
    </div>
  </dialog>
</template>

<style scoped>
.shortcut-settings {
  width: min(580px, calc(100vw - 40px));
  max-width: none;
  max-height: min(650px, calc(100vh - 44px));
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 14px;
  color: var(--ink);
  background: var(--surface);
  box-shadow: 0 28px 75px #202b2545;
  overflow: hidden;
}

.shortcut-settings::backdrop { background: #19231f62; }
.shortcut-form {
  display: flex;
  flex-direction: column;
  max-height: min(650px, calc(100vh - 46px));
}

.shortcut-header {
  display: flex;
  justify-content: space-between;
  align-items: flex-start;
  gap: 15px;
  padding: 19px 22px 15px;
  border-bottom: 1px solid var(--border);
}

.shortcut-header h2 { margin: 0 0 5px; font: 700 20px/1.35 var(--serif); }
.shortcut-header p, .scope-note { margin: 0; color: var(--muted); font-size: 13px; line-height: 1.55; }
.shortcut-header .icon-button { flex: 0 0 auto; }
.shortcut-scroll { min-height: 0; overflow-y: auto; padding: 17px 22px; }
.shortcut-scroll section + section { margin-top: 20px; }
.shortcut-scroll h3 { margin: 0 0 5px; font-size: 14px; font-weight: 650; }
.scope-note { margin-bottom: 8px; }
.shortcut-list { margin: 0; padding: 0; list-style: none; border-top: 1px solid var(--border); }
.shortcut-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  min-height: 37px;
  border-bottom: 1px solid var(--border);
  font-size: 13px;
}

.binding-button {
  min-width: 88px;
  min-height: 27px;
  padding: 2px 9px;
  border: 1px solid var(--border);
  border-radius: 6px;
  color: var(--accent-strong);
  background: var(--surface);
  font-size: 12px;
}

.binding-button:hover:enabled, .binding-button[aria-pressed='true'] {
  border-color: var(--focus);
  background: var(--soft-accent);
}

.binding-button kbd { font-size: 13px; }
.duration-control { display: flex; align-items: center; justify-content: end; gap: 7px; color: var(--muted); }
.duration-control input {
  width: 66px;
  height: 27px;
  padding: 0 6px;
  border: 1px solid var(--border);
  border-radius: 6px;
  color: var(--ink);
  background: var(--surface);
  text-align: end;
}

.duration-control input:focus { outline: 2px solid var(--focus); outline-offset: 1px; }
.duration-control input[aria-invalid='true'] { border-color: #ad614b; }
.shortcut-error { margin: 5px 0 0; color: #a34836; font-size: 12px; line-height: 1.5; }
[data-theme='night'] .shortcut-error { color: #f4b19d; }
.shortcut-footer { padding: 12px 22px 15px; border-top: 1px solid var(--border); }
.shortcut-footer .shortcut-error { margin: 0 0 8px; }
.shortcut-actions { display: flex; gap: 8px; }
.shortcut-actions > :first-child { margin-right: auto; }
.single-key-dialog { width: min(400px, calc(100vw - 40px)); padding: 18px 20px; }
.single-key-dialog h2 { margin: 0 0 6px; font: 700 18px/1.35 var(--serif); }
.single-key-dialog p { margin: 0; color: var(--muted); font-size: 13px; line-height: 1.55; }
.single-key-dialog kbd { color: var(--ink); }
.single-key-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
</style>
