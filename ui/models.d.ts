// Browser-only extensions and playback state. Wire types come from Rust.
export {};
declare global {
  interface Window {
    webkitAudioContext?:typeof AudioContext;
    __featuresPromise?: Promise<Features>;
    __features?: Features;
    __rev?: number;
    __branding?: number;
    __installPrompt?: Event & {prompt(): Promise<void>; userChoice: Promise<{outcome: string}>};
    _live?: {id:number; remaining:number; status:string; fetchedAt:number}[];
  }
  interface Navigator { standalone?: boolean }
  interface SoundGates {
    soundOn?:boolean;
    voiceOn?:boolean;
    toneAllowed?:boolean;
    hasTone?:boolean;
    hasSpeech?:boolean;
    speechSuppressed?:boolean;
  }
}
