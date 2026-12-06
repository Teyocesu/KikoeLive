// Pure helpers for editing the bounded, language-scoped user glossary.

import type { GlossaryEntry, GlossaryScope } from "./api";

export const MAX_GLOSSARY_ENTRIES = 40;

export function entryScope(entry: GlossaryEntry): GlossaryScope {
  return entry.lang ?? "both";
}

export function upsertGlossary(
  current: GlossaryEntry[],
  rawSource: string,
  rawTarget: string,
  scope: GlossaryScope,
): GlossaryEntry[] | null {
  const source = rawSource.trim();
  const target = rawTarget.trim();
  if (!source || !target) return null;
  return [
    ...current.filter((g) => !(g.source === source && entryScope(g) === scope)),
    { source, target, lang: scope },
  ].slice(0, MAX_GLOSSARY_ENTRIES);
}

export function removeGlossaryEntry(
  current: GlossaryEntry[],
  source: string,
  scope: GlossaryScope,
): GlossaryEntry[] {
  return current.filter((g) => !(g.source === source && entryScope(g) === scope));
}
