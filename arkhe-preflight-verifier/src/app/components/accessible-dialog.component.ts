import {A11yModule} from '@angular/cdk/a11y';
import {DOCUMENT, isPlatformBrowser} from '@angular/common';
import {
  ChangeDetectionStrategy,
  Component,
  OnDestroy,
  PLATFORM_ID,
  inject,
  input,
  output,
} from '@angular/core';
import {MatIconModule} from '@angular/material/icon';

let nextDialogTitleId = 0;

@Component({
  selector: 'app-accessible-dialog',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [A11yModule, MatIconModule],
  host: {
    '(document:keydown.escape)': 'onEscapeKey($event)',
  },
  template: `
    <div class="fixed inset-0 z-50 bg-black/70 backdrop-blur-sm flex items-center justify-center p-4">
      <div
        role="dialog"
        aria-modal="true"
        [attr.aria-labelledby]="titleId()"
        tabindex="-1"
        cdkTrapFocus
        [cdkTrapFocusAutoCapture]="true"
        class="bg-slate-900 border border-slate-700 rounded-2xl max-w-lg w-full p-6 shadow-2xl relative">
        <button
          type="button"
          (click)="requestClose()"
          [attr.aria-label]="closeLabel()"
          class="absolute right-4 top-4 text-slate-400 hover:text-white cursor-pointer rounded-lg p-1">
          <mat-icon aria-hidden="true">close</mat-icon>
        </button>
        <div class="flex items-center gap-2 pr-8">
          @if (badge()) {
            <span class="text-xs font-mono font-bold bg-cyan-950 border border-cyan-800 text-cyan-300 px-2 py-0.5 rounded">{{ badge() }}</span>
          }
          <h3 [id]="titleId()" class="text-base font-bold text-white">{{ dialogTitle() }}</h3>
        </div>
        <ng-content />
      </div>
    </div>
  `,
})
export class AccessibleDialogComponent implements OnDestroy {
  private readonly document = inject(DOCUMENT);
  private readonly platformId = inject(PLATFORM_ID);
  private readonly previouslyFocusedElement: HTMLElement | null;

  readonly dialogTitle = input.required<string>();
  readonly badge = input<string>('');
  readonly closeLabel = input<string>('Fechar diálogo');
  readonly titleId = input<string>(`accessible-dialog-title-${++nextDialogTitleId}`);

  readonly closed = output<void>();

  constructor() {
    this.previouslyFocusedElement = isPlatformBrowser(this.platformId)
      ? (this.document.activeElement as HTMLElement | null)
      : null;
  }

  onEscapeKey(event: Event): void {
    event.preventDefault();
    this.requestClose();
  }

  requestClose(): void {
    this.closed.emit();
  }

  ngOnDestroy(): void {
    if (
      isPlatformBrowser(this.platformId) &&
      this.previouslyFocusedElement &&
      this.previouslyFocusedElement.isConnected &&
      typeof this.previouslyFocusedElement.focus === 'function'
    ) {
      this.previouslyFocusedElement.focus();
    }
  }
}
