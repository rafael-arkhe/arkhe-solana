export type ListboxKeyAction =
    | { type: "move"; nextIndex: number }
    | { type: "select"; index: number; restoreFocus: true }
    | { type: "close"; restoreFocus: boolean }
    | { type: "noop" };

export type TriggerKeyAction =
    | { type: "open"; focusIndex: number }
    | { type: "noop" };

/**
 * Pure keyboard state resolver for an open listbox's option list.
 * Supports ArrowDown, ArrowUp, Home, End, Enter, Space, Escape, and Tab.
 */
export function resolveListboxKeyAction(
    key: string,
    currentIndex: number,
    optionCount: number,
): ListboxKeyAction {
    if (optionCount <= 0) {
        return key === "Escape"
            ? { type: "close", restoreFocus: true }
            : { type: "noop" };
    }

    const clampedIndex = Math.max(0, Math.min(currentIndex, optionCount - 1));

    switch (key) {
        case "ArrowDown":
            return {
                type: "move",
                nextIndex: (clampedIndex + 1) % optionCount,
            };
        case "ArrowUp":
            return {
                type: "move",
                nextIndex: (clampedIndex - 1 + optionCount) % optionCount,
            };
        case "Home":
            return { type: "move", nextIndex: 0 };
        case "End":
            return { type: "move", nextIndex: optionCount - 1 };
        case "Enter":
        case " ":
            return { type: "select", index: clampedIndex, restoreFocus: true };
        case "Escape":
            return { type: "close", restoreFocus: true };
        case "Tab":
            return { type: "close", restoreFocus: false };
        default:
            return { type: "noop" };
    }
}

/**
 * Pure keyboard state resolver for the closed listbox trigger button.
 */
export function resolveTriggerKeyAction(
    key: string,
    selectedIndex: number,
    optionCount: number,
): TriggerKeyAction {
    if (optionCount <= 0) {
        return { type: "noop" };
    }

    const safeSelected = Math.max(0, Math.min(selectedIndex, optionCount - 1));

    switch (key) {
        case "ArrowDown":
        case "ArrowUp":
            return { type: "open", focusIndex: safeSelected };
        case "Home":
            return { type: "open", focusIndex: 0 };
        case "End":
            return { type: "open", focusIndex: optionCount - 1 };
        default:
            return { type: "noop" };
    }
}
