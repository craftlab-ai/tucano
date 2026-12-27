/**
 * Motor de áudio 100% procedural (Web Audio API) — zero arquivos externos.
 * Sintetiza ambiência arquitetônica, passos, elevador, mecanismos, prismas, notas musicais e fanfarra.
 */
export class MaatAudioEngine {
  private ctx: AudioContext | null = null;
  private masterGain: GainNode | null = null;
  private droneOsc1: OscillatorNode | null = null;
  private droneOsc2: OscillatorNode | null = null;
  private droneGain: GainNode | null = null;
  private muted = false;
  private initialized = false;

  public unlock(): void {
    if (this.initialized) {
      if (this.ctx && this.ctx.state === 'suspended') {
        void this.ctx.resume();
      }
      return;
    }

    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;

    this.ctx = new AudioCtx();
    this.masterGain = this.ctx.createGain();
    this.masterGain.gain.value = this.muted ? 0 : 0.42;
    this.masterGain.connect(this.ctx.destination);

    // Drone arquitetônico quente e sutil
    const filter = this.ctx.createBiquadFilter();
    filter.type = 'lowpass';
    filter.frequency.value = 340;
    filter.Q.value = 1.2;

    this.droneGain = this.ctx.createGain();
    this.droneGain.gain.value = 0.045;

    this.droneOsc1 = this.ctx.createOscillator();
    this.droneOsc1.type = 'sine';
    this.droneOsc1.frequency.value = 65.41; // C2

    this.droneOsc2 = this.ctx.createOscillator();
    this.droneOsc2.type = 'triangle';
    this.droneOsc2.frequency.value = 98.0; // G2

    this.droneOsc1.connect(filter);
    this.droneOsc2.connect(filter);
    filter.connect(this.droneGain);
    this.droneGain.connect(this.masterGain);

    this.droneOsc1.start();
    this.droneOsc2.start();
    this.initialized = true;
  }

  public isMuted(): boolean {
    return this.muted;
  }

  public toggleMute(): boolean {
    this.muted = !this.muted;
    if (this.masterGain && this.ctx) {
      this.masterGain.gain.setTargetAtTime(this.muted ? 0 : 0.42, this.ctx.currentTime, 0.08);
    }
    return this.muted;
  }

  public updateAmbience(floorNumber: number, maatRatio: number): void {
    if (!this.ctx || !this.droneOsc1 || !this.droneOsc2) return;
    const now = this.ctx.currentTime;
    // Frequência sobe sutilmente com a altitude e se harmoniza com o Índice de Maat
    const base = 65.41 + (floorNumber - 1) * 2.2;
    const fifth = base * (1.498 + maatRatio * 0.002);
    this.droneOsc1.frequency.setTargetAtTime(base, now, 0.5);
    this.droneOsc2.frequency.setTargetAtTime(fifth, now, 0.5);
  }

  public playFootstep(surface: 'stone' | 'wood' | 'metal' = 'stone'): void {
    if (!this.ctx || !this.masterGain || this.muted) return;
    const now = this.ctx.currentTime;
    const osc = this.ctx.createOscillator();
    const gain = this.ctx.createGain();

    const baseFreq = surface === 'wood' ? 140 : surface === 'metal' ? 240 : 105;
    osc.type = surface === 'metal' ? 'triangle' : 'sine';
    osc.frequency.setValueAtTime(baseFreq + Math.random() * 25, now);
    osc.frequency.exponentialRampToValueAtTime(42, now + 0.065);

    gain.gain.setValueAtTime(0.055, now);
    gain.gain.exponentialRampToValueAtTime(0.001, now + 0.075);

    osc.connect(gain);
    gain.connect(this.masterGain);
    osc.start(now);
    osc.stop(now + 0.08);
  }

  public playTone(
    freq: number,
    duration = 0.35,
    type: OscillatorType = 'sine',
    volume = 0.16,
    detune = 0
  ): void {
    if (!this.ctx || !this.masterGain || this.muted) return;
    const now = this.ctx.currentTime;
    const osc = this.ctx.createOscillator();
    const gain = this.ctx.createGain();

    osc.type = type;
    osc.frequency.setValueAtTime(freq, now);
    osc.detune.setValueAtTime(detune, now);

    gain.gain.setValueAtTime(0.001, now);
    gain.gain.linearRampToValueAtTime(volume, now + 0.015);
    gain.gain.exponentialRampToValueAtTime(0.0008, now + duration);

    osc.connect(gain);
    gain.connect(this.masterGain);
    osc.start(now);
    osc.stop(now + duration + 0.02);
  }

  public playMechanismClick(): void {
    this.playTone(220, 0.09, 'triangle', 0.14);
    setTimeout(() => this.playTone(330, 0.12, 'sine', 0.1), 45);
  }

  public playWaterValve(): void {
    this.playTone(185, 0.25, 'triangle', 0.12);
    setTimeout(() => this.playTone(392, 0.35, 'sine', 0.11), 80);
    setTimeout(() => this.playTone(523.25, 0.4, 'sine', 0.09), 150);
  }

  public playPrismCrystal(): void {
    this.playTone(659.25, 0.32, 'sine', 0.12);
    setTimeout(() => this.playTone(987.77, 0.42, 'sine', 0.09), 50);
  }

  public playElevatorMove(): void {
    if (!this.ctx || !this.masterGain || this.muted) return;
    const now = this.ctx.currentTime;
    const osc = this.ctx.createOscillator();
    const gain = this.ctx.createGain();
    osc.type = 'sawtooth';
    osc.frequency.setValueAtTime(92, now);
    osc.frequency.linearRampToValueAtTime(128, now + 0.35);

    const filter = this.ctx.createBiquadFilter();
    filter.type = 'lowpass';
    filter.frequency.value = 260;

    gain.gain.setValueAtTime(0.001, now);
    gain.gain.linearRampToValueAtTime(0.07, now + 0.12);
    gain.gain.exponentialRampToValueAtTime(0.001, now + 0.7);

    osc.connect(filter);
    filter.connect(gain);
    gain.connect(this.masterGain);
    osc.start(now);
    osc.stop(now + 0.72);
  }

  public playElevatorBell(): void {
    this.playTone(880, 0.55, 'sine', 0.11);
    setTimeout(() => this.playTone(1174.66, 0.7, 'sine', 0.09), 140);
  }

  public playError(): void {
    this.playTone(155, 0.22, 'sawtooth', 0.08);
    setTimeout(() => this.playTone(130, 0.26, 'sawtooth', 0.07), 90);
  }

  public playAcousticNote(index: number): void {
    const scale = [261.63, 329.63, 392.0, 523.25]; // C4, E4, G4, C5
    const f = scale[index % scale.length];
    this.playTone(f, 0.65, 'sine', 0.18);
    this.playTone(f * 2, 0.45, 'triangle', 0.06);
  }

  public playRelicPickup(): void {
    const notes = [523.25, 659.25, 783.99, 1046.5];
    notes.forEach((n, i) => {
      setTimeout(() => this.playTone(n, 0.45, 'sine', 0.12), i * 75);
    });
  }

  public playFloorBalanced(): void {
    const chord = [261.63, 329.63, 392.0, 493.88, 587.33];
    chord.forEach((n, i) => {
      setTimeout(() => this.playTone(n, 0.95, 'sine', 0.12), i * 85);
    });
  }

  public playVictoryFanfare(): void {
    const seq = [261.63, 329.63, 392.0, 523.25, 659.25, 783.99, 1046.5];
    seq.forEach((n, i) => {
      setTimeout(() => {
        this.playTone(n, 1.4, 'sine', 0.14);
        this.playTone(n * 0.5, 1.4, 'triangle', 0.07);
      }, i * 115);
    });
  }
}
