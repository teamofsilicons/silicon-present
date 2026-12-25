"use client";

/**
 * A menu of actions behind one trigger: Silicon UI's dropdown menu with a trigger of our own (an icon button for a row's
 * "More actions", or a labelled button) and items that can be links (downloads) as well as actions.
 *
 *   <ActionMenu label="More actions for Q4 review" icon={<MoreHorizontal />} iconOnly items={[{ label: "Rename", onSelect }]} />
 */
import { Fragment, type ReactNode } from "react";
import { ChevronDown } from "lucide-react";
import { Button } from "@teamofsilicons/silicon-ui/button";
import { DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRoot, DropdownMenuSeparator, DropdownMenuTrigger } from "@teamofsilicons/silicon-ui/dropdown-menu";
import styles from "./action-menu.module.css";

export interface ActionMenuItem {
  label: string;
  /** A second, quieter line (what a format is, why something is unavailable). */
  hint?: string;
  icon?: ReactNode;
  onSelect?: () => void;
  /** A link instead of an action (a download goes through the proxy with its file name). */
  href?: string;
  /** Download instead of opening: true (the answer names the file) or the file name to save it as. */
  download?: boolean | string;
  disabled?: boolean;
  destructive?: boolean;
  separatorBefore?: boolean;
  /** A heading above this item (groups). */
  group?: string;
}

export interface ActionMenuProps {
  /** The trigger's accessible name (and its visible words unless `iconOnly`). */
  label: string;
  items: ActionMenuItem[];
  icon?: ReactNode;
  iconOnly?: boolean;
  align?: "start" | "end";
  className?: string;
  /** The menu's own name, when it differs from the trigger's. */
  menuLabel?: string;
}

export function ActionMenu({ label, items, icon, iconOnly = false, align = "end", className, menuLabel }: ActionMenuProps) {
  return (
    <DropdownMenuRoot modal={false}>
      <DropdownMenuTrigger asChild>
        {iconOnly
          ? <Button size="sm" variant="ghost" aria-label={label} className={className}>{icon}</Button>
          : <Button size="sm" variant="secondary" className={className}>{icon}{label}<ChevronDown size={15} strokeWidth={2} aria-hidden="true" /></Button>}
      </DropdownMenuTrigger>
      <DropdownMenuContent className={styles.menu} align={align} aria-label={menuLabel ?? label}>
        {items.map((item, index) => {
          const text = item.hint ? <span className={styles.text}><span>{item.label}</span><span className={styles.hint}>{item.hint}</span></span> : item.label;
          const shared = { icon: item.icon, disabled: item.disabled, textValue: item.label };
          return (
            <Fragment key={`${item.label}-${index}`}>
              {item.separatorBefore ? <DropdownMenuSeparator /> : null}
              {item.group ? <DropdownMenuLabel>{item.group}</DropdownMenuLabel> : null}
              {item.href
                ? <DropdownMenuItem {...shared} asChild><a href={item.href} download={typeof item.download === "string" ? item.download : item.download ? "" : undefined} onClick={item.onSelect}>{text}</a></DropdownMenuItem>
                : <DropdownMenuItem {...shared} destructive={item.destructive} onSelect={item.onSelect}>{text}</DropdownMenuItem>}
            </Fragment>
          );
        })}
      </DropdownMenuContent>
    </DropdownMenuRoot>
  );
}
