import type { SavedWorkflow } from '../store/savedWorkflowStore';

/**
 * Renders the saved-workflow catalog for the system prompt — the `workflow`
 * counterpart of `skills.ts`'s `composeSkillCatalog`, and appended by
 * `agentLoop.ts` under the same `subagentsEnabled` gate that offers
 * `WORKFLOW_TOOL` itself. Empty string when nothing is saved, so the
 * `.filter(Boolean)` section join drops it entirely.
 */
export function composeSavedWorkflowCatalog(saved: SavedWorkflow[]): string {
  if (saved.length === 0) return '';
  return [
    '## Saved workflows',
    'Call the `workflow` tool with `{"saved": "<name>"}` (omitting "phases") to re-run one of these previously saved workflows:',
    ...saved.map((entry) => {
      const agents = entry.spec.phases.reduce((sum, phase) => sum + phase.agents.length, 0);
      const description = entry.spec.description.length > 0 ? entry.spec.description : 'no description';
      return `- ${entry.spec.name} — ${description} (${entry.spec.phases.length} phases, ${agents} agents)`;
    }),
  ].join('\n');
}
