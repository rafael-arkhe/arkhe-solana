// @vitest-environment jsdom

import { act, cleanup, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Link, MemoryRouter, Route, Routes, useLocation, useNavigate } from 'react-router-dom';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { WORKSPACE_MODE_SESSION_KEY } from './demoWorkspace';
import { useWorkspaceModeSync } from './useWorkspaceModeSync';

function RouterModeProbe({ onEnterLiveMode }: { onEnterLiveMode?: () => void }) {
  const routerLocation = useLocation();
  const routerNavigate = useNavigate();
  const { mode, setMode } = useWorkspaceModeSync({
    routerLocation,
    routerNavigate,
    onEnterLiveMode,
  });

  return (
    <div>
      <p data-testid="mode">{mode}</p>
      <p data-testid="url">{`${routerLocation.pathname}${routerLocation.search}`}</p>
      <button type="button" onClick={() => setMode('demo')}>
        Set Demo
      </button>
      <button type="button" onClick={() => setMode('live')}>
        Set Live
      </button>
      <Link to="/next?tab=proof">Next Bare</Link>
      <Link to="/next?mode=live">Next Live</Link>
    </div>
  );
}

function StandaloneModeProbe({ onEnterLiveMode }: { onEnterLiveMode?: () => void }) {
  const { mode, setMode } = useWorkspaceModeSync({ onEnterLiveMode });
  return (
    <div>
      <p data-testid="standalone-mode">{mode}</p>
      <button type="button" onClick={() => setMode('demo')}>
        Standalone Demo
      </button>
      <button type="button" onClick={() => setMode('live')}>
        Standalone Live
      </button>
    </div>
  );
}

describe('useWorkspaceModeSync', () => {
  beforeEach(() => {
    window.sessionStorage.clear();
    window.history.replaceState({}, '', '/creator');
  });

  afterEach(() => {
    cleanup();
    window.sessionStorage.clear();
  });

  it('syncs setMode with sessionStorage, router URL, and onEnterLiveMode callback', async () => {
    const user = userEvent.setup();
    const onEnterLiveMode = vi.fn();

    render(
      <MemoryRouter initialEntries={['/creator']}>
        <Routes>
          <Route path="*" element={<RouterModeProbe onEnterLiveMode={onEnterLiveMode} />} />
        </Routes>
      </MemoryRouter>,
    );

    expect(screen.getByTestId('mode').textContent).toBe('live');

    await user.click(screen.getByRole('button', { name: 'Set Demo' }));
    await waitFor(() => {
      expect(screen.getByTestId('mode').textContent).toBe('demo');
      expect(screen.getByTestId('url').textContent).toBe('/creator?mode=demo');
    });
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('demo');
    expect(onEnterLiveMode).not.toHaveBeenCalled();

    // Navigating to a bare route preserves existing query params and appends mode=demo
    await user.click(screen.getByRole('link', { name: 'Next Bare' }));
    await waitFor(() => {
      expect(screen.getByTestId('mode').textContent).toBe('demo');
      expect(screen.getByTestId('url').textContent).toBe('/next?tab=proof&mode=demo');
    });

    // Explicit ?mode=live overrides demo mode and notifies onEnterLiveMode
    await user.click(screen.getByRole('link', { name: 'Next Live' }));
    await waitFor(() => {
      expect(screen.getByTestId('mode').textContent).toBe('live');
    });
    expect(window.sessionStorage.getItem(WORKSPACE_MODE_SESSION_KEY)).toBe('live');
    expect(onEnterLiveMode).toHaveBeenCalledTimes(1);
  });

  it('synchronizes with window history and popstate events outside a router', async () => {
    const user = userEvent.setup();
    const onEnterLiveMode = vi.fn();

    render(<StandaloneModeProbe onEnterLiveMode={onEnterLiveMode} />);
    expect(screen.getByTestId('standalone-mode').textContent).toBe('live');

    await user.click(screen.getByRole('button', { name: 'Standalone Demo' }));
    expect(screen.getByTestId('standalone-mode').textContent).toBe('demo');
    expect(window.location.search).toContain('mode=demo');

    // Simulate browser back/forward popstate to an explicit live URL
    act(() => {
      window.history.replaceState({}, '', '/creator?mode=live');
      window.dispatchEvent(new PopStateEvent('popstate'));
    });

    expect(screen.getByTestId('standalone-mode').textContent).toBe('live');
    expect(onEnterLiveMode).toHaveBeenCalledTimes(1);
  });
});
