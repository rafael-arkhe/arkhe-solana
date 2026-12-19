import { ThemeProvider } from '@arkhe/ui/shell';
import {
  type ComponentType,
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from 'react';
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import {
  type CongestionPolicy,
  createAdaptiveCongestionController,
  type FeeEnvelopeDecision,
  type FeeTelemetryProvider,
} from './anchor/client';
import { AppShell } from './components/AppShell';
import { StatusBanner } from './components/StatusBanner';
import CreatorDashboard from './pages/CreatorDashboard';
import type { ChainRecoveryUiState } from './solana/chainRecoveryState';
import { SolanaProvider } from './solana/SolanaProvider';
import { formatRouteLoadingLabel, SOLANA_STATUS_MESSAGES } from './solana/statusMessages';

const FullstackArchitecture = lazy(() => import('./pages/FullstackArchitecture'));
const ProvenanceWormgraph = lazy(() => import('./pages/ProvenanceWormgraph'));
const RoyaltiesSolanaBlinks = lazy(() => import('./pages/RoyaltiesSolanaBlinks'));
const WorkRegistrationC2Pa = lazy(() => import('./pages/WorkRegistrationC2Pa'));
const WebGPUBenchmarkPage = lazy(() => import('./ui/pages/WebGPUBenchmarkPage'));

export interface RouteLoadingFallbackProps {
  label?: string;
}

export function RouteLoadingFallback({
  label = SOLANA_STATUS_MESSAGES.routing.defaultLoadingLabel,
}: RouteLoadingFallbackProps) {
  return (
    <div
      role="status"
      aria-live="polite"
      aria-busy="true"
      className="bg-surface-container-low border border-outline-variant rounded-xl p-6 flex items-center gap-3 text-sm text-on-surface-variant"
    >
      <span
        aria-hidden="true"
        className="inline-block w-4 h-4 rounded-full border-2 border-primary border-t-transparent animate-spin shrink-0"
      />
      <span>{label}</span>
    </div>
  );
}

export interface LazyRouteDefinition {
  path: '/architecture' | '/wormgraph' | '/royalties' | '/registration' | '/benchmark';
  label: string;
  Component: ComponentType;
}

export const LAZY_ROUTES: readonly LazyRouteDefinition[] = [
  {
    path: '/architecture',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.architecture,
    Component: FullstackArchitecture,
  },
  {
    path: '/wormgraph',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.wormgraph,
    Component: ProvenanceWormgraph,
  },
  {
    path: '/royalties',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.royalties,
    Component: RoyaltiesSolanaBlinks,
  },
  {
    path: '/registration',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.registration,
    Component: WorkRegistrationC2Pa,
  },
  {
    path: '/benchmark',
    label: SOLANA_STATUS_MESSAGES.routing.routeLabels.benchmark,
    Component: WebGPUBenchmarkPage,
  },
];

function CreatorRedirect() {
  const location = useLocation();
  return <Navigate to={{ pathname: '/creator', search: location.search }} replace />;
}

export interface CongestionStatusBannerProps {
  decision: FeeEnvelopeDecision | null;
  onRecheck?: () => void;
  isChecking?: boolean;
}

export function CongestionStatusBanner({
  decision,
  onRecheck,
  isChecking = false,
}: CongestionStatusBannerProps) {
  if (!decision || (decision.decision === 'SEND' && !decision.recoveredFromHold)) {
    return null;
  }

  const variant =
    decision.decision === 'HOLD_OOD_FEE_CAP'
      ? 'error'
      : decision.decision === 'BACKOFF'
        ? 'status'
        : 'success';

  const title =
    decision.decision === 'HOLD_OOD_FEE_CAP'
      ? 'HOLD — Proteção contra congestionamento OOD'
      : decision.decision === 'BACKOFF'
        ? 'BACKOFF — Congestionamento elevado na Solana'
        : 'Congestionamento normalizado — Envio liberado';

  const observedFormatted = decision.observedPercentileMicroLamportsPerCu.toLocaleString('pt-BR');
  const capFormatted = decision.maxMicroLamportsPerCu.toLocaleString('pt-BR');
  const recommendedFormatted = decision.recommendedMicroLamportsPerCu.toLocaleString('pt-BR');
  const backoffFormatted = decision.backoffMs.toLocaleString('pt-BR');

  return (
    <div className="max-w-7xl mx-auto px-4 pt-3">
      <StatusBanner
        variant={variant}
        title={title}
        dataTestId="congestion-status-banner"
        action={
          onRecheck && decision.decision !== 'SEND' ? (
            <button
              type="button"
              onClick={onRecheck}
              disabled={isChecking}
              data-testid="congestion-recheck-btn"
              className="min-h-6 px-3 py-1 rounded-md border border-current text-xs font-medium hover:opacity-90 disabled:opacity-50 cursor-pointer"
            >
              {isChecking ? 'Reavaliando...' : 'Reavaliar congestionamento'}
            </button>
          ) : undefined
        }
      >
        <div className="space-y-1">
          <p className="break-words">{decision.reason}</p>
          <p className="font-mono text-[11px] opacity-90 break-words">
            <span>Estado: {decision.decision}</span>
            {' · '}
            <span>Observado: {observedFormatted} µLamports/CU</span>
            {' · '}
            <span>Teto: {capFormatted} µLamports/CU</span>
            {decision.decision === 'SEND' ? (
              <>
                {' · '}
                <span>Taxa aplicada: {recommendedFormatted} µLamports/CU</span>
              </>
            ) : (
              <>
                {' · '}
                <span>Backoff: {backoffFormatted} ms</span>
                {' · '}
                <span>Tentativa: {decision.attempt}</span>
              </>
            )}
          </p>
        </div>
      </StatusBanner>
    </div>
  );
}

export interface AppRoutesProps {
  recoveryStateOverride?: ChainRecoveryUiState;
  congestionDecision?: FeeEnvelopeDecision | null;
  onRecheckCongestion?: () => void;
  isCheckingCongestion?: boolean;
}

export function AppRoutes({
  recoveryStateOverride,
  congestionDecision = null,
  onRecheckCongestion,
  isCheckingCongestion = false,
}: AppRoutesProps = {}) {
  return (
    <>
      <CongestionStatusBanner
        decision={congestionDecision}
        onRecheck={onRecheckCongestion}
        isChecking={isCheckingCongestion}
      />
      <Routes>
        <Route element={<AppShell recoveryStateOverride={recoveryStateOverride} />}>
          <Route path="/" element={<CreatorRedirect />} />
          <Route path="/creator" element={<CreatorDashboard />} />
          {LAZY_ROUTES.map(({ path, label, Component }) => (
            <Route
              key={path}
              path={path}
              element={
                <Suspense
                  fallback={<RouteLoadingFallback label={formatRouteLoadingLabel(label)} />}
                >
                  <Component />
                </Suspense>
              }
            />
          ))}
          <Route path="*" element={<CreatorRedirect />} />
        </Route>
      </Routes>
    </>
  );
}

export interface AppProps {
  congestionProvider?: FeeTelemetryProvider;
  congestionPolicy?: Partial<CongestionPolicy>;
  initialCongestionDecision?: FeeEnvelopeDecision | null;
}

function App({
  congestionProvider,
  congestionPolicy,
  initialCongestionDecision = null,
}: AppProps = {}) {
  const controller = useMemo(
    () =>
      congestionProvider
        ? createAdaptiveCongestionController(congestionProvider, congestionPolicy)
        : null,
    [congestionProvider, congestionPolicy],
  );
  const [congestionDecision, setCongestionDecision] = useState<FeeEnvelopeDecision | null>(
    initialCongestionDecision,
  );
  const [isCheckingCongestion, setIsCheckingCongestion] = useState(false);

  const evaluateCongestion = useCallback(async () => {
    if (!controller) return;
    setIsCheckingCongestion(true);
    try {
      const next = await controller.evaluate();
      setCongestionDecision(next);
    } finally {
      setIsCheckingCongestion(false);
    }
  }, [controller]);

  useEffect(() => {
    if (!controller) return;
    let cancelled = false;
    setIsCheckingCongestion(true);
    void controller
      .evaluate()
      .then((next) => {
        if (!cancelled) {
          setCongestionDecision(next);
        }
      })
      .finally(() => {
        if (!cancelled) {
          setIsCheckingCongestion(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [controller]);

  useEffect(() => {
    if (!controller || !congestionDecision) return;
    if (congestionDecision.allowSend || congestionDecision.backoffMs <= 0) return;

    const timer = window.setTimeout(() => {
      void evaluateCongestion();
    }, congestionDecision.backoffMs);

    return () => {
      window.clearTimeout(timer);
    };
  }, [controller, congestionDecision, evaluateCongestion]);

  return (
    <ThemeProvider defaultTheme="dark">
      <BrowserRouter>
        <SolanaProvider>
          <AppRoutes
            congestionDecision={congestionDecision}
            onRecheckCongestion={controller ? () => void evaluateCongestion() : undefined}
            isCheckingCongestion={isCheckingCongestion}
          />
        </SolanaProvider>
      </BrowserRouter>
    </ThemeProvider>
  );
}

export default App;
