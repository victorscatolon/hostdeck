import type { Component } from "vue";

export interface MenuItem {
  label?: string;
  icon?: Component;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  checked?: boolean;
  separator?: boolean;
  run?: () => void;
}
export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}
