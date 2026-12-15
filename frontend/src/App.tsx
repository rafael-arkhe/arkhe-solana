import { ThemeProvider } from '@arkhe/ui/shell';
import { BrowserRouter, Navigate, Route, Routes, useLocation } from 'react-router-dom';
import { AppShell } from './components/AppShell';
import CreatorDashboard from './pages/CreatorDashboard';
import FullstackArchitecture from './pages/FullstackArchitecture';
import ProvenanceWormgraph from './pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from './pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from './pages/WorkRegistrationC2Pa';
import { SolanaProvider } from './solana/SolanaProvider';
import WebGPUBenchmarkPage from './ui/pages/WebGPUBenchmarkPage';

function CreatorRedirect() {
  const location = useLocation();
  return <Navigate to={{ pathname: '/creator', search: location.search }} replace />;
}

function App() {
  return (
    <ThemeProvider defaultTheme="dark">
      <BrowserRouter>
        <SolanaProvider>
          <Routes>
            <Route element={<AppShell />}>
              <Route path="/" element={<CreatorRedirect />} />
              <Route path="/creator" element={<CreatorDashboard />} />
              <Route path="/architecture" element={<FullstackArchitecture />} />
              <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
              <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
              <Route path="/registration" element={<WorkRegistrationC2Pa />} />
              <Route path="/benchmark" element={<WebGPUBenchmarkPage />} />
              <Route path="*" element={<CreatorRedirect />} />
            </Route>
          </Routes>
        </SolanaProvider>
      </BrowserRouter>
    </ThemeProvider>
  );
}

export default App;
