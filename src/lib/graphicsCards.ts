import { invoke } from "@tauri-apps/api/core";

/** One card as the engine lists it; see `src-tauri/src/graphics_cards.rs`. */
export interface GraphicsCard {
  name: string;
  description: string;
  totalMemoryBytes: number;
  freeMemoryBytes: number;
}

export interface ChosenCard {
  name: string;
  description: string;
  /** Missing on every card: the engine splits by free memory. */
  share?: number;
}

export interface GraphicsCardsStatus {
  cards: GraphicsCard[];
  choice: { cards: ChosenCard[] };
  /** Whether models run on a card already when none is chosen. */
  usedWithoutChoice: boolean;
  problem: string | null;
}

export const MAX_SHARE = 100;

export function graphicsCardsStatus(refresh: boolean): Promise<GraphicsCardsStatus> {
  return invoke("graphics_cards_status", { refresh });
}

export function chooseGraphicsCards(cards: ChosenCard[]): Promise<GraphicsCardsStatus> {
  return invoke("graphics_cards_choose", { choice: { cards } });
}

/** The choice after a card was ticked or unticked, in the order of the list. */
export function toggleCard(status: GraphicsCardsStatus, card: GraphicsCard): ChosenCard[] {
  const chosen = new Map(status.choice.cards.map((entry) => [entry.name, entry]));
  const ownShares = status.choice.cards.some((entry) => entry.share != null);
  if (!chosen.delete(card.name)) {
    chosen.set(card.name, {
      name: card.name,
      description: card.description,
      ...(ownShares ? { share: 1 } : {}),
    });
  }
  const cards = status.cards.flatMap((entry) => chosen.get(entry.name) ?? []);
  // One card takes everything, so a share would say nothing.
  return cards.length > 1 ? cards : withShares(cards, false);
}

/** The same cards with a share each, or with none so that the engine decides. */
export function withShares(cards: ChosenCard[], own: boolean): ChosenCard[] {
  return cards.map(({ name, description, share }) =>
    own ? { name, description, share: share ?? 1 } : { name, description },
  );
}

export function sharePercent(cards: ChosenCard[], name: string): number {
  const total = cards.reduce((sum, card) => sum + (card.share ?? 0), 0);
  const share = cards.find((card) => card.name === name)?.share ?? 0;
  return total === 0 ? 0 : Math.round((share / total) * 100);
}
