import {TestBed} from '@angular/core/testing';
import {App} from './app';

describe('App', () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [App],
    }).compileComponents();
  });

  it('should create the app', () => {
    const fixture = TestBed.createComponent(App);
    const app = fixture.componentInstance;
    expect(app).toBeTruthy();
  });

  it('renders exactly one main h1 heading in the header', () => {
    const fixture = TestBed.createComponent(App);
    fixture.detectChanges();
    const root = fixture.nativeElement as HTMLElement;
    const h1s = root.querySelectorAll('h1');
    expect(h1s.length).toBe(1);
    expect(h1s[0].textContent?.trim()).toBe('Arkhe Preflight Studio');
  });

  it('renders keyboard-accessible sr-only upload inputs in the audio tab', () => {
    const fixture = TestBed.createComponent(App);
    fixture.componentInstance.activeTab.set('audio');
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const fileInputs = Array.from(root.querySelectorAll('input[type="file"]'));
    expect(fileInputs.length).toBe(2);
    for (const input of fileInputs) {
      expect(input.classList.contains('sr-only')).toBe(true);
      expect(input.classList.contains('hidden')).toBe(false);
      const label = input.closest('label');
      expect(label).toBeTruthy();
      expect(label?.className).toContain('focus-within:outline-2');
      expect(label?.className).toContain('focus-within:outline-cyan-400');
    }
  });

  it('renders accessible dialog semantics and labelled search input in the matrix tab', () => {
    const fixture = TestBed.createComponent(App);
    fixture.componentInstance.activeTab.set('matrix');
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const searchInput = root.querySelector('#matrix-search-input') as HTMLInputElement;
    expect(searchInput).toBeTruthy();
    expect(root.querySelector('label[for="matrix-search-input"]')).toBeTruthy();
    expect(searchInput.className).not.toContain('focus:outline-none');
    expect(searchInput.className).toContain('placeholder-slate-400');

    fixture.componentInstance.selectedCheck.set({
      id: 'I1a',
      name: 'Integridade SHA-256 Áudio A',
      result: 'PASS',
      severity: 'hard',
      detail: 'SHA-256 verificado',
    });
    fixture.detectChanges();

    const dialog = root.querySelector('[role="dialog"]');
    expect(dialog).toBeTruthy();
    expect(dialog?.getAttribute('aria-modal')).toBe('true');
    expect(dialog?.getAttribute('aria-labelledby')).toBe('check-details-dialog-title');

    document.dispatchEvent(new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
    fixture.detectChanges();
    expect(fixture.componentInstance.selectedCheck()).toBeNull();
  });

  it('labels the MMR SVG with role="img", aria-labelledby, and <title>', () => {
    const fixture = TestBed.createComponent(App);
    fixture.componentInstance.activeTab.set('mmr');
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const svg = root.querySelector('svg[role="img"]');
    expect(svg).toBeTruthy();
    expect(svg?.getAttribute('aria-labelledby')).toBe('mmr-tree-svg-title');
    const title = svg?.querySelector('title#mmr-tree-svg-title');
    expect(title?.textContent).toContain('Merkle Mountain Range');
  });

  it('associates labels and removes focus:outline-none on Solana inspector and JSON editor fields', () => {
    const fixture = TestBed.createComponent(App);
    fixture.componentInstance.activeTab.set('solana');
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const txInput = root.querySelector('#solana-tx-signature-input') as HTMLInputElement;
    expect(txInput).toBeTruthy();
    expect(root.querySelector('label[for="solana-tx-signature-input"]')).toBeTruthy();
    expect(txInput.className).not.toContain('focus:outline-none');
    expect(txInput.className).toContain('placeholder-slate-400');

    fixture.componentInstance.activeTab.set('editor');
    fixture.detectChanges();

    const jsonEditor = root.querySelector('#ledger-json-editor') as HTMLTextAreaElement;
    expect(jsonEditor).toBeTruthy();
    expect(root.querySelector('label[for="ledger-json-editor"]')).toBeTruthy();
    expect(jsonEditor.className).not.toContain('focus:outline-none');
  });
});
