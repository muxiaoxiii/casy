const SOUND_KEY = "casy-next-sound-enabled";

let sharedCtx: AudioContext | null = null;

function getCtx(): AudioContext | null {
  if (typeof window === "undefined") return null;
  if (window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return null;
  if (!isSoundEnabled()) return null;
  const AudioCtor = window.AudioContext || (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!AudioCtor) return null;
  if (!sharedCtx) {
    sharedCtx = new AudioCtor();
  }
  if (sharedCtx.state === "suspended") {
    sharedCtx.resume().catch(() => {});
  }
  return sharedCtx;
}

export function isSoundEnabled(): boolean {
  const raw = localStorage.getItem(SOUND_KEY);
  return raw === null ? true : raw === "1";
}

export function setSoundEnabled(enabled: boolean): void {
  localStorage.setItem(SOUND_KEY, enabled ? "1" : "0");
}

export function playCheckChime(): void {
  const ctx = getCtx();
  if (!ctx) return;
  const now = ctx.currentTime;
  const notes = [523.25, 659.25];
  notes.forEach((freq, idx) => {
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(freq, now + idx * 0.055);
    gain.gain.setValueAtTime(0.001, now + idx * 0.055);
    gain.gain.exponentialRampToValueAtTime(0.06, now + idx * 0.055 + 0.015);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.055 + 0.19);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(now + idx * 0.055);
    osc.stop(now + idx * 0.055 + 0.21);
  });
}

export function playWaxSealStamp(): void {
  const ctx = getCtx();
  if (!ctx) return;
  const now = ctx.currentTime;

  const thud = ctx.createOscillator();
  const thudGain = ctx.createGain();
  thud.type = "triangle";
  thud.frequency.setValueAtTime(140, now);
  thud.frequency.exponentialRampToValueAtTime(58, now + 0.14);
  thudGain.gain.setValueAtTime(0.09, now);
  thudGain.gain.exponentialRampToValueAtTime(0.0001, now + 0.16);
  thud.connect(thudGain);
  thudGain.connect(ctx.destination);
  thud.start(now);
  thud.stop(now + 0.17);

  const bell = ctx.createOscillator();
  const bellGain = ctx.createGain();
  bell.type = "sine";
  bell.frequency.setValueAtTime(784, now + 0.05);
  bellGain.gain.setValueAtTime(0.001, now + 0.05);
  bellGain.gain.exponentialRampToValueAtTime(0.045, now + 0.07);
  bellGain.gain.exponentialRampToValueAtTime(0.0001, now + 0.34);
  bell.connect(bellGain);
  bellGain.connect(ctx.destination);
  bell.start(now + 0.05);
  bell.stop(now + 0.35);
}

export function playFocusBell(): void {
  const ctx = getCtx();
  if (!ctx) return;
  const now = ctx.currentTime;
  [440, 659.25, 880].forEach((freq, idx) => {
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(freq, now);
    gain.gain.setValueAtTime(0.001, now);
    gain.gain.exponentialRampToValueAtTime(0.045 / (idx + 1), now + 0.03);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + 1.1);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(now);
    osc.stop(now + 1.15);
  });
}

export function playDuckDeliveryChime(): void {
  const ctx = getCtx();
  if (!ctx) return;
  const now = ctx.currentTime;
  // Crisp playful courier bell triad: C5 -> E5 -> G5 -> C6
  const notes = [523.25, 659.25, 783.99, 1046.5];
  notes.forEach((freq, idx) => {
    const t = now + idx * 0.075;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = idx === notes.length - 1 ? "triangle" : "sine";
    osc.frequency.setValueAtTime(freq, t);
    gain.gain.setValueAtTime(0.001, t);
    gain.gain.exponentialRampToValueAtTime(idx === notes.length - 1 ? 0.07 : 0.05, t + 0.018);
    gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.28);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(t);
    osc.stop(t + 0.3);
  });
}

export function playInboxZeroChime(): void {
  const ctx = getCtx();
  if (!ctx) return;
  const now = ctx.currentTime;
  // Warm major 9th resolution chord for end-of-day completion
  const notes = [523.25, 659.25, 783.99, 987.77, 1174.66];
  notes.forEach((freq, idx) => {
    const t = now + idx * 0.06;
    const osc = ctx.createOscillator();
    const gain = ctx.createGain();
    osc.type = "sine";
    osc.frequency.setValueAtTime(freq, t);
    gain.gain.setValueAtTime(0.001, t);
    gain.gain.exponentialRampToValueAtTime(0.045, t + 0.025);
    gain.gain.exponentialRampToValueAtTime(0.0001, t + 0.55);
    osc.connect(gain);
    gain.connect(ctx.destination);
    osc.start(t);
    osc.stop(t + 0.58);
  });
}
