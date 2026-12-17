/** What the administrator is correcting: one title, an album or an artist. */
export type EditTarget =
  | { track: string }
  | { album: string; artist: string; library?: string; imageUrl?: string | null; edited?: boolean }
  | { artist: string; album?: undefined; library?: string; imageUrl?: string | null; edited?: boolean };

/** The dialog is shown once, by the music player, above every page. */
export const editor = $state<{ target: EditTarget | null }>({ target: null });
