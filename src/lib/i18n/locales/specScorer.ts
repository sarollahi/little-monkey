/**
 * Agent-Ready Spec Scorer (ROADMAP.md Phase 7, item 4): the English
 * texts. Every other language has its own in this folder, and
 * `localeSync.test.ts` fails when one is missing.
 */
export const specScorerLocale: Record<string, string> = {
  "SpecScorer.scoringLabel": "Checking how agent-ready this issue is…",
  "SpecScorer.bannerHeading": "This issue may be too vague for an autonomous run",
  "SpecScorer.bannerIntro": "Agent-readiness score: {{score}}/100 — {{summary}}",
  "SpecScorer.missingInfoHeading": "Answer these before starting an autonomous run:",
  "SpecScorer.dimensionsHeading": "Score breakdown",
  "SpecScorer.dimension.clarity": "Clarity",
  "SpecScorer.dimension.scope": "Scope",
  "SpecScorer.dimension.missingContext": "Missing context",
  "SpecScorer.dimension.testability": "Testability",
  "SpecScorer.dimension.dependencies": "Dependencies",
  "SpecScorer.dimension.agentReadiness": "Agent readiness",
  "SpecScorer.readyNote": "Agent-readiness check passed ({{score}}/100).",
  "SpecScorer.advisoryNote": "Advisory only — you can still start a run regardless.",
  "SpecScorer.rescoreButton": "Re-check",
  "SpecScorer.errorNote": "Could not check this issue's agent-readiness right now.",
};
