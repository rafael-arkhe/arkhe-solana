export type FocusAccent = "primary" | "tertiary";

export function getFormControlClassName(
    accent: FocusAccent = "primary",
    extraClassName = "",
): string {
    const focusClasses =
        accent === "tertiary"
            ? "focus:border-tertiary focus:ring-2 focus:ring-tertiary"
            : "focus:border-primary focus:ring-2 focus:ring-primary";

    return [
        "bg-surface-container border border-outline-interactive rounded-lg text-sm text-on-surface placeholder:text-outline focus:outline-none focus:ring-offset-2 focus:ring-offset-surface-container-low transition-colors",
        focusClasses,
        extraClassName,
    ]
        .filter(Boolean)
        .join(" ");
}
