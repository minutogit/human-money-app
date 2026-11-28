// src/main.tsx
import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
import './App.css';
import './i18n';
import { ErrorBoundary } from './components/ui/ErrorBoundary';
import { installGlobalErrorHandlers } from './utils/log';

installGlobalErrorHandlers();

// Frontend logs are handled via utils/log.ts -> backend log_to_backend
ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
    <React.StrictMode>
        <ErrorBoundary>
            <App />
        </ErrorBoundary>
    </React.StrictMode>
);