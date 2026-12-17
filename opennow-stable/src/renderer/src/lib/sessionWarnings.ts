import type { LocalSessionTimerWarningState, StreamWarningState } from "./appTypes";
import { normalizeMembershipTier } from "./queueAds";

type TranslateFunction = typeof import("../i18n").t;

export function warningTone(code: StreamWarningState["code"]): StreamWarningState["tone"] {
  if (code === 3) {
    return "critical";
  }
  return "warn";
}

export function warningMessage(t: TranslateFunction, code: StreamWarningState["code"]): string {
  if (code === 1) return t("session.warnings.sessionTimeLimitApproaching");
  if (code === 2) return t("session.warnings.idleTimeoutApproaching");
  return t("session.warnings.maximumSessionTimeApproaching");
}

export function getFreeTierSessionLimitSeconds(
  membershipTier: string | undefined,
  providerCode: string | undefined,
): number | null {
  if (normalizeMembershipTier(membershipTier) !== "FREE") return null;
  return providerCode?.trim().toUpperCase() === "TWM" ? 30 * 60 : 60 * 60;
}

export function getFreeTierWarningStage(
  previousSeconds: number | null,
  currentSeconds: number,
  limitSeconds: number,
): LocalSessionTimerWarningState["stage"] | null {
  const crossed = (threshold: number) =>
    threshold < limitSeconds && (previousSeconds === null
      ? currentSeconds === threshold
      : previousSeconds > threshold && currentSeconds <= threshold);

  if (crossed(60)) return "free-tier-final-minute";
  if (crossed(15 * 60)) return "free-tier-15m";
  if (crossed(30 * 60)) return "free-tier-30m";
  return null;
}

export function getLocalSessionTimerWarning(
  t: TranslateFunction,
  stage: LocalSessionTimerWarningState["stage"],
  secondsLeft: number,
): StreamWarningState {
  if (stage === "free-tier-30m") {
    return {
      code: 1,
      message: t("session.warnings.freeTier30MinutesRemaining"),
      tone: "warn",
    };
  }

  if (stage === "free-tier-15m") {
    return {
      code: 1,
      message: t("session.warnings.freeTier15MinutesRemaining"),
      tone: "warn",
    };
  }

  return {
    code: 1,
    message: t("session.warnings.freeTierEndsSoon"),
    tone: "critical",
    secondsLeft: Math.max(0, secondsLeft),
  };
}
