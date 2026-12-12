import {ChangeDetectionStrategy, Component, input, output} from '@angular/core';
import {MatIconModule} from '@angular/material/icon';

let nextUploadInputId = 0;

@Component({
  selector: 'app-accessible-file-upload',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [MatIconModule],
  template: `
    <label
      [attr.for]="inputId()"
      [attr.title]="tooltip()"
      class="relative px-3 py-2 rounded-xl bg-slate-800 hover:bg-slate-700 text-slate-200 text-xs font-medium inline-flex items-center gap-1 cursor-pointer focus-within:outline-2 focus-within:outline-cyan-400 focus-within:outline-offset-2">
      <mat-icon class="text-sm" aria-hidden="true">{{ icon() }}</mat-icon>
      <span>{{ label() }}</span>
      @if (srLabelSuffix()) {
        <span class="sr-only"> {{ srLabelSuffix() }}</span>
      }
      <input
        type="file"
        [id]="inputId()"
        [attr.accept]="accept()"
        class="sr-only"
        (change)="onFileChange($event)" />
    </label>
  `,
})
export class AccessibleFileUploadComponent {
  readonly label = input<string>('Carregar');
  readonly srLabelSuffix = input<string>('');
  readonly tooltip = input<string>('Substituir por arquivo local');
  readonly accept = input<string>('audio/*');
  readonly icon = input<string>('upload_file');
  readonly inputId = input<string>(`accessible-file-upload-${++nextUploadInputId}`);

  readonly fileSelected = output<Event>();

  onFileChange(event: Event): void {
    this.fileSelected.emit(event);
  }
}
