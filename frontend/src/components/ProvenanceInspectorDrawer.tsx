import { useState } from 'react';
import { Check, Copy, Download, GitBranch, X } from 'lucide-react';
import {
  buildWorkJsonLd,
  downloadJsonLdFile,
  formatMmrLeaf,
  type ArkheWork,
} from '../context/workspaceTypes';

interface ProvenanceInspectorDrawerProps {
  work: ArkheWork | null;
  mmrRoot: string;
  open: boolean;
  docked: boolean;
  onClose: () => void;
}

export default function ProvenanceInspectorDrawer({
  work,
  mmrRoot,
  open,
  docked,
  onClose,
}: ProvenanceInspectorDrawerProps) {
  const [copiedField, setCopiedField] = useState<'blake3' | 'mint' | null>(null);

  if (!open || !work) return null;

  const handleCopy = async (field: 'blake3' | 'mint', text: string) => {
    try {
      if (navigator.clipboard) {
        await navigator.clipboard.writeText(text);
      }
      setCopiedField(field);
      window.setTimeout(() => {
        setCopiedField((current) => (current === field ? null : current));
      }, 1500);
    } catch {
      setCopiedField(field);
      window.setTimeout(() => setCopiedField(null), 1500);
    }
  };

  const handleExportJsonLd = () => {
    const payload = buildWorkJsonLd(work, mmrRoot);
    const slug = work.title
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-|-$/g, '');
    downloadJsonLdFile(`arkhe-provenance-${slug || work.id}.jsonld`, payload);
  };

  return (
    <>
      {!docked && (
        <button
          type="button"
          aria-label="Fechar inspetor de proveniência"
          onClick={onClose}
          className="fixed inset-0 top-16 z-30 bg-black/50 backdrop-blur-[1px] xl:hidden"
        />
      )}
      <aside
        aria-label="Inspetor de Proveniência"
        className={`fixed top-16 right-0 bottom-8 z-40 w-[340px] max-w-[92vw] bg-surface-container-low border-l border-outline-variant/60 p-6 flex flex-col justify-between overflow-y-auto custom-scrollbar ${
          docked ? '' : 'shadow-2xl'
        }`}
      >
        <div className="space-y-5">
          {/* Drawer Header */}
          <div className="flex items-start justify-between gap-2 pb-4 border-b border-outline-variant/60">
            <div className="min-w-0">
              <span className="block font-body-sm text-xs font-medium text-tertiary mb-1">
                Inspetor de Proveniência
              </span>
              <h2
                className="font-headline-sm text-lg font-semibold text-on-surface leading-snug"
                data-testid="inspector-title"
              >
                {work.title}
              </h2>
            </div>
            <div className="flex items-center gap-1.5 shrink-0">
              <span
                className={`px-2.5 py-1 rounded-full border text-xs font-medium ${
                  work.c2paStatus === 'valid'
                    ? 'bg-secondary/10 border-secondary/30 text-secondary'
                    : 'bg-primary/10 border-primary/30 text-primary'
                }`}
              >
                {work.c2paStatus === 'valid' ? 'C2PA Válido' : 'Pendente'}
              </span>
              <button
                type="button"
                onClick={onClose}
                aria-label="Fechar inspetor"
                title="Fechar inspetor"
                className="p-1 rounded-md text-on-surface-variant hover:text-on-surface hover:bg-surface-container-high transition-colors"
              >
                <X className="w-4 h-4" />
              </button>
            </div>
          </div>

          {/* BLAKE3 Digest */}
          <div className="space-y-2">
            <label className="block text-xs font-medium text-on-surface-variant">
              Digest BLAKE3 Completo
            </label>
            <div className="flex items-start justify-between gap-2 p-2.5 rounded-lg bg-surface-container-lowest border border-outline-variant/60">
              <code
                className="font-code-sm text-xs text-on-surface break-all tabular-nums leading-relaxed"
                data-testid="inspector-blake3"
              >
                {work.blake3}
              </code>
              <button
                type="button"
                onClick={() => handleCopy('blake3', work.blake3)}
                title="Copiar digest BLAKE3"
                aria-label="Copiar digest BLAKE3"
                className="p-1.5 rounded-md text-on-surface-variant hover:text-tertiary hover:bg-surface-container transition-colors shrink-0"
              >
                {copiedField === 'blake3' ? (
                  <Check className="w-4 h-4 text-secondary" />
                ) : (
                  <Copy className="w-4 h-4" />
                )}
              </button>
            </div>
          </div>

          {/* WormGraph MMR Leaf */}
          <div className="p-3.5 rounded-lg bg-surface-container border border-outline-variant/60 flex items-center justify-between">
            <div>
              <span className="block text-xs font-medium text-on-surface-variant">
                Folha MMR WormGraph
              </span>
              <span
                className="font-code-md text-sm font-medium text-on-surface tabular-nums"
                data-testid="inspector-mmr"
              >
                {formatMmrLeaf(work.mmrLeaf)}
              </span>
            </div>
            <GitBranch className="w-5 h-5 text-tertiary" />
          </div>

          {/* Token-2022 Mint Address */}
          <div className="space-y-2">
            <label className="block text-xs font-medium text-on-surface-variant">
              Endereço Mint Token-2022
            </label>
            <div className="flex items-center justify-between gap-2 p-2.5 rounded-lg bg-surface-container-lowest border border-outline-variant/60">
              <code
                className="font-code-sm text-xs text-on-surface truncate tabular-nums"
                data-testid="inspector-mint"
              >
                {work.mintAddress}
              </code>
              <button
                type="button"
                onClick={() => handleCopy('mint', work.mintAddress)}
                title="Copiar endereço Mint"
                aria-label="Copiar endereço Mint"
                className="p-1.5 rounded-md text-on-surface-variant hover:text-tertiary hover:bg-surface-container transition-colors shrink-0"
              >
                {copiedField === 'mint' ? (
                  <Check className="w-4 h-4 text-secondary" />
                ) : (
                  <Copy className="w-4 h-4" />
                )}
              </button>
            </div>
          </div>

          {/* Provenance Metadata */}
          <div className="p-3.5 rounded-lg bg-surface-container/60 border border-outline-variant/50 space-y-2.5 text-xs">
            <div className="flex items-center justify-between gap-2">
              <span className="text-on-surface-variant">Modelo de IA</span>
              <span className="text-on-surface font-medium text-right">{work.aiModel}</span>
            </div>
            <div className="flex items-center justify-between gap-2">
              <span className="text-on-surface-variant">Licença</span>
              <span className="text-on-surface font-medium text-right">{work.license}</span>
            </div>
            <div className="flex items-center justify-between gap-2">
              <span className="text-on-surface-variant">Taxa Transfer Hook</span>
              <span className="font-code-sm text-secondary font-medium tabular-nums">
                {work.hookFeePercent.toFixed(1)}%
              </span>
            </div>
            {work.hashBackend && (
              <div className="flex items-center justify-between gap-2">
                <span className="text-on-surface-variant">Backend BLAKE3</span>
                <span className="font-code-sm text-tertiary uppercase">
                  {work.hashBackend}
                  {typeof work.hashTimeMs === 'number' ? ` (${work.hashTimeMs.toFixed(2)} ms)` : ''}
                </span>
              </div>
            )}
          </div>
        </div>

        {/* Primary Drawer Action */}
        <div className="pt-5 mt-5 border-t border-outline-variant/60">
          <button
            type="button"
            onClick={handleExportJsonLd}
            data-testid="export-jsonld-btn"
            className="w-full h-10 px-4 rounded-lg bg-primary-container text-on-primary-container text-sm font-medium hover:bg-inverse-primary transition-colors flex items-center justify-center gap-2"
          >
            <Download className="w-4 h-4" />
            <span>Baixar Relatório JSON-LD</span>
          </button>
        </div>
      </aside>
    </>
  );
}
