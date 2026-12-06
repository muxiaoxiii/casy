/**
 * Shared companion-pool auto-fold & drag-target helpers (Motif 2).
 *
 * Contract:
 * - When `manualOpen !== null`, honor the user's explicit toggle (`!manualOpen`).
 * - When `manualOpen === null`, collapse automatically if the main canvas has
 *   items (`mainCount > 0`), and auto-expand when the main canvas is empty (`mainCount === 0`).
 */
export function shouldAutoCollapseCompanionPool(
  mainCount: number,
  manualOpen: boolean | null
): boolean {
  if (manualOpen !== null) return !manualOpen;
  return mainCount > 0;
}

export const COMPANION_HIT_ATTRS = {
  ganttYmd: "data-gantt-ymd",
  boardStatus: "data-kanban-status",
  dossierMatter: "data-dossier-matter",
  dossierStage: "data-dossier-stage",
  todaySlot: "data-top3-slot",
  evidenceRowIndex: "data-evidence-row-index",
} as const;

export function formatCompanionSummaryLabel(
  poolTitle: string,
  count: number,
  collapsed: boolean,
  emptyHint?: string
): string {
  if (count === 0) {
    return emptyHint ? `${poolTitle} (0) · ${emptyHint}` : `${poolTitle} (0)`;
  }
  return collapsed ? `${poolTitle} (${count}) · 点击展开或拖拽归位` : `${poolTitle} (${count})`;
}
