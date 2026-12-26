import type { LocaleCode } from "./locales";
import { en } from "./locales/enAll";
import { fr } from "./locales/fr";
import { frSettings } from "./locales/frSettings";
import { de } from "./locales/de";
import { deSettings } from "./locales/deSettings";
import { hi } from "./locales/hi";
import { hiSettings } from "./locales/hiSettings";
import { id } from "./locales/id";
import { idSettings } from "./locales/idSettings";
import { it } from "./locales/it";
import { itSettings } from "./locales/itSettings";
import { ja } from "./locales/ja";
import { jaSettings } from "./locales/jaSettings";
import { ko } from "./locales/ko";
import { koSettings } from "./locales/koSettings";
import { pt } from "./locales/pt";
import { ptSettings } from "./locales/ptSettings";
import { es419 } from "./locales/es419";
import { es419Settings } from "./locales/es419Settings";
import { esES } from "./locales/esES";
import { esESSettings } from "./locales/esESSettings";

/**
 * Complete locale registry for build-time validation. Runtime code imports
 * only the active dictionary through `index.ts`; keeping this aggregate in a
 * separate module lets the i18n lint inspect every locale without putting all
 * of them in the application entry bundle.
 */
export const ALL_TRANSLATIONS: Record<LocaleCode, Record<string, string>> = {
  "en-US": en,
  "fr-FR": { ...fr, ...frSettings },
  "de-DE": { ...de, ...deSettings },
  "hi-IN": { ...hi, ...hiSettings },
  "id-ID": { ...id, ...idSettings },
  "it-IT": { ...it, ...itSettings },
  "ja-JP": { ...ja, ...jaSettings },
  "ko-KR": { ...ko, ...koSettings },
  "pt-BR": { ...pt, ...ptSettings },
  "es-419": { ...es419, ...es419Settings },
  "es-ES": { ...esES, ...esESSettings },
};
