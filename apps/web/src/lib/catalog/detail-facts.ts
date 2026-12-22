import type { Work } from './api';
import type { Progress } from '../player/progress';

/** Texte réellement renseigné : ni vide, ni une des mentions génériques (« Média local »…). */
export function meaningfulText(value: string | null | undefined, placeholders: readonly string[] = []): value is string {
  const text = value?.trim();
  return Boolean(text) && !placeholders.includes(text as string);
}

/** Longueur à partir de laquelle l'en-tête coupe le synopsis ; l'onglet « Détails » le donne alors en entier. */
export const HERO_SYNOPSIS_LENGTH = 240;

export type StartTarget = { episode: Work; season: number };

/**
 * Épisode à lancer quand rien n'est en cours : le premier non vu, saisons dans l'ordre et
 * hors-série ignorés. `null` si une saison qui précède n'est pas chargée (on ne sait pas si
 * elle a été vue) ou si tout ce qui est chargé est vu : la fiche ouvre alors la liste.
 */
export function startTarget(series: Work, history: readonly Progress[], loaded: readonly Work[] = [], loadedSeason?: number): StartTarget | null {
  const watched = new Set(history.filter(item => item.watched).map(item => item.workId));
  const seasons = [...(series.seasons ?? [])].filter(season => season.number > 0).sort((a, b) => a.number - b.number);
  for (const season of seasons) {
    const episodes = season.episodes.length ? season.episodes : season.number === loadedSeason ? loaded : [];
    const episode = episodes.find(item => item.available !== false && !watched.has(item.id));
    if (episode) return { episode, season: season.number };
    if (episodes.length < (season.episodeCount ?? episodes.length)) return null;
  }
  return null;
}

export type ResumeTarget = { episode: Work; season: number; progress: Progress };

/**
 * Épisode à reprendre depuis la fiche d'une série : la première entrée d'historique
 * (la plus récente) de cette série encore en cours, si l'épisode est déjà chargé
 * (saisons de la fiche ou page d'épisodes affichée). Sinon `null` : la fiche
 * propose alors simplement d'ouvrir l'onglet Épisodes.
 */
export function resumeTarget(
  series: Work,
  history: readonly Progress[],
  resumable: (progress: Progress) => boolean,
  loaded: readonly Work[] = [],
  loadedSeason?: number
): ResumeTarget | null {
  const progress = history.find(item => item.seriesId === series.id && resumable(item));
  if (!progress) return null;
  for (const season of series.seasons ?? []) {
    const episode = season.episodes.find(item => item.id === progress.workId);
    if (episode) return { episode, season: season.number, progress };
  }
  const episode = loaded.find(item => item.id === progress.workId);
  if (!episode) return null;
  return { episode, season: episode.seasonNumber ?? loadedSeason ?? 1, progress };
}
