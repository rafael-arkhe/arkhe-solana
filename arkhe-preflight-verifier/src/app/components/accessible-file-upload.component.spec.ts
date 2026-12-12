import {TestBed} from '@angular/core/testing';
import {AccessibleFileUploadComponent} from './accessible-file-upload.component';

describe('AccessibleFileUploadComponent', () => {
  beforeEach(async () => {
    await TestBed.configureTestingModule({
      imports: [AccessibleFileUploadComponent],
    }).compileComponents();
  });

  it('renders an sr-only file input associated with a focus-within styled label', () => {
    const fixture = TestBed.createComponent(AccessibleFileUploadComponent);
    fixture.componentRef.setInput('inputId', 'test-audio-upload');
    fixture.componentRef.setInput('label', 'Carregar');
    fixture.componentRef.setInput('srLabelSuffix', 'arquivo de áudio para Deck A');
    fixture.detectChanges();

    const root = fixture.nativeElement as HTMLElement;
    const label = root.querySelector('label');
    const input = root.querySelector('input[type="file"]');
    const icon = root.querySelector('mat-icon');

    expect(label).toBeTruthy();
    expect(label?.getAttribute('for')).toBe('test-audio-upload');
    expect(label?.className).toContain('focus-within:outline-2');
    expect(label?.className).toContain('focus-within:outline-cyan-400');
    expect(label?.className).toContain('focus-within:outline-offset-2');

    expect(input).toBeTruthy();
    expect(input?.id).toBe('test-audio-upload');
    expect(input?.classList.contains('sr-only')).toBe(true);
    expect(input?.classList.contains('hidden')).toBe(false);

    expect(icon?.getAttribute('aria-hidden')).toBe('true');
  });

  it('emits fileSelected when the file input changes', () => {
    const fixture = TestBed.createComponent(AccessibleFileUploadComponent);
    fixture.detectChanges();

    let emittedEvent: Event | null = null;
    fixture.componentInstance.fileSelected.subscribe(ev => {
      emittedEvent = ev;
    });

    const input = (fixture.nativeElement as HTMLElement).querySelector('input[type="file"]') as HTMLInputElement;
    const changeEvent = new Event('change');
    input.dispatchEvent(changeEvent);

    expect(emittedEvent).toBe(changeEvent);
  });
});
