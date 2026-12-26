import { describe, test, expect, vi, beforeEach } from "vitest";
import { render, screen, fireEvent, waitFor } from "@testing-library/svelte";
import { invoke } from "@tauri-apps/api/core";
import SpeechServer from "../../src/lib/Settings/SpeechServer.svelte";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const model = (id: string, likely_speech = false, voices: string[] = []) => ({ id, name: id, likely_speech, voices });
let check: any;
let voices: any;
let calls: { cmd: string; args: any }[];

beforeEach(() => {
  calls = [];
  check = { ok: true, message: "Connected. Found 1 speech model.", models: [model("qwen3-tts", true), model("big-chat")] };
  voices = { voices: ["butler", "modern"], message: "" };
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation(async (cmd: string, args?: any) => {
    calls.push({ cmd, args });
    const answer = cmd === "check_speech_server" ? check : cmd === "list_speech_voices" ? voices : null;
    return typeof answer === "function" ? answer(args) : answer;
  });
});

function open(speech_server?: any) {
  const cfg = { tts: { speech_server } } as any;
  const onchange = vi.fn();
  const view = render(SpeechServer, { cfg, onchange });
  const trigger = (id: string) => screen.getByTestId(id).querySelector(".custom-select-trigger") as HTMLElement;
  const box = (id: string) => screen.getByTestId(id).querySelector("input") as HTMLInputElement;
  return { ...view, cfg, onchange, trigger, box };
}
const separate = { separate: true, endpoint: "", api_key: null, model: "", voice: "" };

describe("A separate speaking server", () => {
  test("is off for existing settings, and nothing is asked of any server", async () => {
    open(undefined);
    expect((screen.getByTestId("same-server") as HTMLInputElement).checked).toBe(true);
    expect(screen.queryByTestId("speech-endpoint")).toBeNull();
    expect(calls).toEqual([]);
  });

  test("turning it on shows its settings and saves the choice", async () => {
    const { cfg, onchange } = open(undefined);
    await fireEvent.click(screen.getByTestId("same-server"));
    expect(screen.getByTestId("speech-endpoint")).toBeTruthy();
    expect(cfg.tts.speech_server.separate).toBe(true);
    expect(onchange).toHaveBeenCalled();
  });

  test("Test connection fills the pickers and picks the only speech model", async () => {
    const { cfg, trigger } = open(separate);
    await fireEvent.change(screen.getByTestId("speech-endpoint"), { target: { value: "http://box/v1" } });
    await fireEvent.input(screen.getByTestId("speech-endpoint"), { target: { value: "http://box/v1" } });
    await fireEvent.click(screen.getByText("Test connection"));
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    expect(screen.getByTestId("speech-server-status").textContent).toContain("Found 1 speech model");
    expect(cfg.tts.speech_server.model).toBe("qwen3-tts");
    expect(calls.map((c) => c.cmd)).toEqual(["check_speech_server", "list_speech_voices"]);
    expect(calls[1].args).toEqual({ endpoint: "http://box/v1", apiKey: null, model: "qwen3-tts" });

    await fireEvent.click(trigger("speech-voice"));
    await fireEvent.click(await screen.findByText("butler"));
    expect(cfg.tts.speech_server.voice).toBe("butler");
  });

  test("a model that is not clearly a speech one is never asked for voices by itself", async () => {
    const { cfg, trigger } = open({ ...separate, endpoint: "http://box/v1", model: "qwen3-tts", voice: "butler" });
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    calls = [];
    await fireEvent.click(trigger("speech-model"));
    await fireEvent.click(await screen.findByText("big-chat"));
    expect(cfg.tts.speech_server).toMatchObject({ model: "big-chat", voice: "" });
    expect(calls).toEqual([]);
    await fireEvent.click(screen.getByText("Refresh voices"));
    await waitFor(() => expect(calls.find((c) => c.cmd === "list_speech_voices")?.args.model).toBe("big-chat"));
  });

  test("Refresh voices shows a voice added since, when the server lists voices with its models", async () => {
    check = { ok: true, message: "Connected.", models: [model("qwen3-tts", true, ["butler"])] };
    const { cfg, trigger } = open({ ...separate, endpoint: "http://box/v1", model: "qwen3-tts", voice: "butler" });
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    check = { ok: true, message: "Connected.", models: [model("qwen3-tts", true, ["butler", "sarah"])] };
    await fireEvent.click(screen.getByText("Refresh voices"));
    await waitFor(() => expect(screen.queryByTestId("speech-voices-note")).toBeNull());
    await fireEvent.click(trigger("speech-voice"));
    expect(await screen.findByText("sarah")).toBeTruthy();
    expect(cfg.tts.speech_server.voice).toBe("butler");
  });

  test("a failed refresh says why and keeps the voices already listed", async () => {
    const { trigger } = open({ ...separate, endpoint: "http://box/v1", model: "qwen3-tts", voice: "butler" });
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    check = { ok: false, message: "Could not connect to the server.", models: [] };
    await fireEvent.click(screen.getByText("Refresh voices"));
    await waitFor(() => expect(screen.getByTestId("speech-voices-note").textContent).toContain("Could not connect"));
    expect(trigger("speech-voice").textContent).toContain("butler");
  });

  test("names can be typed where the server lists nothing", async () => {
    check = { ok: true, message: "Connected, but the server does not list its models.", models: [] };
    voices = { voices: [], message: "The server does not list its voices." };
    const { cfg, box } = open({ ...separate, endpoint: "http://box/v1" });
    await waitFor(() => expect(screen.getByTestId("speech-voices-note").textContent).toContain("does not list its voices"));
    for (const [id, value] of [["speech-model", "tts-1"], ["speech-voice", "nova"]]) {
      await fireEvent.input(box(id), { target: { value } });
      await fireEvent.change(box(id));
    }
    expect(cfg.tts.speech_server).toMatchObject({ model: "tts-1", voice: "nova" });
  });

  test("a new address does not keep the old server's model and voice", async () => {
    const { cfg, trigger } = open({ ...separate, endpoint: "http://old/v1", model: "qwen3-tts", voice: "butler" });
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    check = { ok: true, message: "Connected.", models: [model("kokoro", true)] };
    voices = { voices: ["af_sky"], message: "" };
    await fireEvent.input(screen.getByTestId("speech-endpoint"), { target: { value: "http://new/v1" } });
    await fireEvent.change(screen.getByTestId("speech-endpoint"));
    await fireEvent.click(screen.getByText("Test connection"));
    await waitFor(() => expect(trigger("speech-voice")).toBeTruthy());
    expect(cfg.tts.speech_server).toMatchObject({ endpoint: "http://new/v1", model: "kokoro", voice: "" });
  });

  test("a failed connection is shown and keeps the saved choices", async () => {
    check = { ok: false, message: "Could not connect to the server.", models: [] };
    const { cfg, box } = open({ ...separate, endpoint: "http://box/v1", model: "m", voice: "v" });
    await waitFor(() => expect(screen.getByTestId("speech-server-status").textContent).toContain("Could not connect"));
    expect([box("speech-model").value, box("speech-voice").value]).toEqual(["m", "v"]);
    expect(cfg.tts.speech_server).toMatchObject({ model: "m", voice: "v" });
    expect(calls.some((c) => c.cmd === "list_speech_voices")).toBe(false);
  });

  test("a saved voice the server no longer has stays visible", async () => {
    const { trigger } = open({ ...separate, endpoint: "http://box/v1", model: "qwen3-tts", voice: "gone" });
    await waitFor(() => expect(trigger("speech-voice")?.textContent).toContain("gone (not listed)"));
  });

  test("an answer for an address that was changed meanwhile is ignored", async () => {
    let finish: (v: any) => void = () => {};
    check = () => new Promise((r) => (finish = r));
    const { cfg } = open({ ...separate, endpoint: "http://old/v1" });
    await waitFor(() => expect(calls.length).toBe(1));
    await fireEvent.input(screen.getByTestId("speech-endpoint"), { target: { value: "http://new/v1" } });
    await fireEvent.change(screen.getByTestId("speech-endpoint"));
    finish({ ok: true, message: "old server", models: [model("old-tts", true)] });
    await new Promise((r) => setTimeout(r, 20));
    expect(screen.queryByText("old server")).toBeNull();
    expect(cfg.tts.speech_server.model).toBe("");
    expect(calls.length).toBe(1);
  });
});
