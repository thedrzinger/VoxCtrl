<script lang="ts">
  // A speaking server apart from the one that recognizes speech: its address,
  // key, model and voice. "Test connection" fills the pickers from what the
  // server lists; whatever it does not list is typed in instead.
  import { invoke } from "@tauri-apps/api/core";
  import { onMount } from "svelte";
  import CustomSelect from "./CustomSelect.svelte";
  import VxIcon from "../ui/VxIcon.svelte";
  import type { AppConfig } from "../../stores/config";

  let { cfg = $bindable(), onchange }: { cfg: AppConfig; onchange: () => void } = $props();

  interface SpeechModel {
    id: string;
    name: string;
    likely_speech: boolean;
    voices: string[];
  }

  const EMPTY = { separate: false, endpoint: "", api_key: null, model: "", voice: "" };
  // Held here so the fields follow a change at once; `save` writes them back.
  let server = $state({ ...EMPTY, ...(cfg.tts.speech_server ?? {}) });

  let testing = $state(false);
  let result = $state<{ ok: boolean; message: string } | null>(null);
  let models = $state<SpeechModel[]>([]);
  let voices = $state<string[]>([]);
  let voicesLoading = $state(false);
  let voicesNote = $state("");
  // Answers to a question asked before the address or model changed are dropped.
  let asked = 0;
  // Another address was entered, so the model and voice may be the old server's.
  let moved = false;

  function save() {
    cfg.tts.speech_server = { ...server, api_key: server.api_key || null };
    onchange();
  }

  function toggled(e: Event) {
    server.separate = !(e.target as HTMLInputElement).checked;
    save();
  }

  function addressChanged() {
    asked++;
    moved = true;
    testing = voicesLoading = false;
    result = null;
    models = [];
    voices = [];
    voicesNote = "";
    save();
  }

  async function testConnection() {
    const mine = ++asked;
    testing = true;
    voicesLoading = false;
    result = null;
    voicesNote = "";
    try {
      const check = await invoke<{ ok: boolean; message: string; models: SpeechModel[] }>("check_speech_server", {
        endpoint: server.endpoint,
        apiKey: server.api_key || null,
      });
      if (mine !== asked) return;
      result = check;
      models = check.models ?? [];
      if (moved && check.ok) {
        moved = false;
        if (models.length && !models.some((m) => m.id === server.model)) {
          server.model = server.voice = "";
          save();
        }
      }
      // Only when there is nothing to choose between.
      const speech = models.filter((m) => m.likely_speech);
      if (!server.model && speech.length === 1) {
        server.model = speech[0].id;
        save();
      }
    } catch (e) {
      if (mine !== asked) return;
      result = { ok: false, message: String(e) };
    } finally {
      if (mine === asked) testing = false;
    }
    // A model that does not look like a speech one is not asked for voices by
    // itself: the server might load a large chat model to answer.
    const chosen = models.find((m) => m.id === server.model);
    if (result?.ok && (chosen ? chosen.likely_speech : !models.length)) await loadVoices();
    else voices = [];
  }

  async function loadVoices() {
    const mine = ++asked;
    const listed = models.find((m) => m.id === server.model)?.voices ?? [];
    voicesNote = "";
    voices = listed;
    if (listed.length) return;
    voicesLoading = true;
    try {
      const found = await invoke<{ voices: string[]; message: string }>("list_speech_voices", {
        endpoint: server.endpoint,
        apiKey: server.api_key || null,
        model: server.model,
      });
      if (mine !== asked) return;
      voices = found.voices ?? [];
      voicesNote = found.message ?? "";
    } catch (e) {
      if (mine === asked) voicesNote = String(e);
    } finally {
      if (mine === asked) voicesLoading = false;
    }
  }

  // Some servers list the voices along with the models, so both are asked again.
  async function refreshVoices() {
    const mine = ++asked;
    voicesNote = "";
    voicesLoading = true;
    try {
      const check = await invoke<{ ok: boolean; message: string; models: SpeechModel[] }>("check_speech_server", {
        endpoint: server.endpoint,
        apiKey: server.api_key || null,
      });
      if (mine !== asked) return;
      if (!check.ok) {
        voicesNote = check.message;
        return;
      }
      models = check.models ?? [];
    } catch (e) {
      if (mine === asked) voicesNote = String(e);
      return;
    } finally {
      if (mine === asked) voicesLoading = false;
    }
    await loadVoices();
  }

  async function modelChosen() {
    asked++;
    voicesLoading = false;
    // A voice belongs to a model.
    server.voice = "";
    voices = [];
    voicesNote = "";
    save();
    if (models.find((m) => m.id === server.model)?.likely_speech) await loadVoices();
  }

  const modelOptions = $derived.by(() => {
    const mixed = models.some((m) => m.likely_speech) && models.some((m) => !m.likely_speech);
    const options: { value: string; label: string; group?: string }[] = [{ value: "", label: "Server default" }];
    for (const m of models) {
      options.push({
        value: m.id,
        label: m.name,
        ...(mixed ? { group: m.likely_speech ? "Speech models" : "Other models" } : {}),
      });
    }
    // A saved choice the server no longer lists stays visible.
    if (server.model && !models.some((m) => m.id === server.model)) {
      options.push({ value: server.model, label: `${server.model} (not listed)` });
    }
    return options;
  });

  const voiceOptions = $derived.by(() => {
    const options = [{ value: "", label: "Default voice" }, ...voices.map((v) => ({ value: v, label: v }))];
    if (server.voice && !voices.includes(server.voice)) {
      options.push({ value: server.voice, label: `${server.voice} (not listed)` });
    }
    return options;
  });

  onMount(() => {
    if (server.separate && server.endpoint.trim()) testConnection();
  });
</script>

<label class="field">
  <span>Use the same server as speech recognition</span>
  <input type="checkbox" checked={!server.separate} onchange={toggled} data-testid="same-server" />
</label>

{#if server.separate}
  <p class="hint">
    Speech is made on the server below and played here. Any server with an OpenAI-style
    <code>/v1/audio/speech</code> works, and so does a VoxCtrl server. The text to speak is sent to it.
  </p>
  <label class="field">
    <span>Address</span>
    <input
      type="text"
      bind:value={server.endpoint}
      onchange={addressChanged}
      placeholder="http://my-server:8000/v1"
      spellcheck="false"
      data-testid="speech-endpoint"
    />
  </label>
  <label class="field">
    <span>API key (optional)</span>
    <input
      type="password"
      bind:value={server.api_key}
      onchange={addressChanged}
      placeholder="Leave blank if none is needed"
      data-testid="speech-key"
    />
  </label>
  <div class="action-row">
    <button
      type="button"
      class="vx-btn vx-primary"
      onclick={testConnection}
      disabled={testing || !server.endpoint.trim()}
    >
      {#if testing}
        <span class="vx-spinner" aria-hidden="true"></span> Testing…
      {:else}
        <VxIcon name="zap" size={14} /> Test connection
      {/if}
    </button>
    {#if result}
      <span class="vx-pill" class:good={result.ok} class:bad={!result.ok} data-testid="speech-server-status">
        {result.message}
      </span>
    {/if}
  </div>

  <label class="field" data-testid="speech-model">
    <span>Model</span>
    {#if models.length}
      <CustomSelect bind:value={server.model} options={modelOptions} onchange={modelChosen} />
    {:else}
      <input type="text" bind:value={server.model} onchange={save} placeholder="Server default" spellcheck="false" />
    {/if}
  </label>
  <label class="field" data-testid="speech-voice">
    <span>Voice</span>
    {#if voices.length}
      <CustomSelect bind:value={server.voice} options={voiceOptions} onchange={save} />
    {:else}
      <input type="text" bind:value={server.voice} onchange={save} placeholder="Default voice" spellcheck="false" />
    {/if}
  </label>
  {#if voicesLoading}
    <div class="vx-banner cyan" data-testid="speech-voices-note">
      <span class="vx-spinner" aria-hidden="true"></span>
      <span>Getting the voices. The server may have to load the model first…</span>
    </div>
  {:else if voicesNote}
    <p class="hint" data-testid="speech-voices-note">{voicesNote}</p>
  {/if}
  {#if result?.ok}
    <div class="action-row">
      <button type="button" class="vx-btn" onclick={refreshVoices} disabled={voicesLoading}>
        {#if voicesLoading}
          <span class="vx-spinner" aria-hidden="true"></span> Refreshing…
        {:else}
          <VxIcon name="refresh" size={14} /> Refresh voices
        {/if}
      </button>
    </div>
  {/if}
  <p class="hint">Press <strong>Test TTS</strong> above to hear it.</p>
{/if}

<style>
  input[type="text"],
  input[type="password"] {
    width: 340px;
    max-width: 65%;
  }
  .action-row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 8px 0;
    flex-wrap: wrap;
  }
  /* Some messages are a whole sentence. */
  .action-row .vx-pill {
    white-space: normal;
  }
</style>
