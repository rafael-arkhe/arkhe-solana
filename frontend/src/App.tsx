import { BrowserRouter, Routes, Route, Navigate } from 'react-router-dom';
import TopBarShell from './ui/components/TopBarShell';
import WebGPUBenchmarkPage from './ui/pages/WebGPUBenchmarkPage';
import CreatorDashboard from './pages/CreatorDashboard';
import FullstackArchitecture from './pages/FullstackArchitecture';
import ProvenanceWormgraph from './pages/ProvenanceWormgraph';
import RoyaltiesSolanaBlinks from './pages/RoyaltiesSolanaBlinks';
import WorkRegistrationC2Pa from './pages/WorkRegistrationC2Pa';

function App() {
  return (
    <BrowserRouter>
      <Routes>
        <Route element={<TopBarShell />}>
          <Route path="/" element={<Navigate to="/creator" replace />} />
          <Route path="/creator" element={<CreatorDashboard />} />
          <Route path="/registration" element={<WorkRegistrationC2Pa />} />
          <Route path="/benchmark" element={<WebGPUBenchmarkPage />} />
          <Route path="/architecture" element={<FullstackArchitecture />} />
          <Route path="/wormgraph" element={<ProvenanceWormgraph />} />
          <Route path="/royalties" element={<RoyaltiesSolanaBlinks />} />
          <Route path="*" element={<Navigate to="/creator" replace />} />
        </Route>
      </Routes>
    </BrowserRouter>
  );
}

export default App;
