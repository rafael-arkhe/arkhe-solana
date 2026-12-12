import {Component, signal} from '@angular/core';
import {TestBed} from '@angular/core/testing';
import {AccessibleDialogComponent} from './accessible-dialog.component';

@Component({
  imports: [AccessibleDialogComponent],
  template: `
    <button id="opener-btn" type="button" (click)="open.set(true)">Abrir</button>
    @if (open()) {
      <app-accessible-dialog
        badge="I1a"
        dialogTitle="Integridade SHA-256"
        titleId="test-dialog-title"
        closeLabel="Fechar detalhes"
        (closed)="open.set(false)">
        <p>Detalhes do teste</p>
        <button id="inner-close-btn" type="button" (click)="open.set(false)">Fechar</button>
      </app-accessible-dialog>
    }
  `,
})
class DialogHostComponent {
  readonly open = signal(false);
}

describe('AccessibleDialogComponent', () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [DialogHostComponent],
    }).compileComponents();
  });

  it('exposes dialog ARIA semantics, CDK focus trap, labelled close button, Escape dismissal, and restores opener focus', () => {
    const fixture = TestBed.createComponent(DialogHostComponent);
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const opener = root.querySelector('#opener-btn') as HTMLButtonElement;
    document.body.appendChild(root);

    try {
      opener.focus();
      expect(document.activeElement).toBe(opener);

      opener.click();
      fixture.detectChanges();

      const dialog = root.querySelector('[role="dialog"]') as HTMLElement;
      expect(dialog).toBeTruthy();
      expect(dialog.getAttribute('aria-modal')).toBe('true');
      expect(dialog.getAttribute('aria-labelledby')).toBe('test-dialog-title');

      const title = root.querySelector('#test-dialog-title');
      expect(title?.textContent?.trim()).toBe('Integridade SHA-256');

      const closeButton = dialog.querySelector('button[aria-label="Fechar detalhes"]') as HTMLButtonElement;
      expect(closeButton).toBeTruthy();
      expect(closeButton.querySelector('mat-icon')?.getAttribute('aria-hidden')).toBe('true');

      // CDK focus trap anchors are attached around the dialog element
      expect(dialog.parentElement?.querySelectorAll('.cdk-focus-trap-anchor').length).toBeGreaterThanOrEqual(2);

      // Pressing Escape dismisses the dialog and restores focus to opener
      document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
      fixture.detectChanges();

      expect(root.querySelector('[role="dialog"]')).toBeNull();
      expect(document.activeElement).toBe(opener);
    } finally {
      root.remove();
    }
  });
});
