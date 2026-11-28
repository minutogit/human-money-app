// src/main.tsx
import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './App.css';
import './i18n';
import { ErrorBoundary } from './components/ui/ErrorBoundary';
import { installGlobalErrorHandlers, setFrontendDebugLogging } from './utils/log';
import { settingsService } from './services/settingsService';

installGlobalErrorHandlers();
void settingsService
    .getDebugLogging()
    .then((enabled) => {
        if (typeof enabled === 'boolean') {
            setFrontendDebugLogging(enabled);
        }
    })
    .catch(() => {});

// Frontend logs are handled via utils/log.ts -> backend log_to_backend
ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
    <React.StrictMode>
        <ErrorBoundary>
            <App />
        </ErrorBoundary>
    </React.StrictMode>
);