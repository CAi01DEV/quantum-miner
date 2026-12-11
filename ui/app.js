const invoke = window.__TAURI__.core.invoke;
const $ = id => document.getElementById(id);

let running = false;
let busy = false;
let online = false;
let risksAccepted = false;

function controls() {
 $('start').disabled = !online || running || busy ||
   !$('address').value.trim();
 $('stop').disabled = !running || busy;
 $('pool').disabled = running || busy;
 $('address').disabled = running || busy;
 
}


$('address').oninput = controls;

$('start').onclick = () => {
 if (running || busy || !online) return;
 if (!risksAccepted) {
  $('risk-dialog').showModal();
  return;
 }
 beginMining();
};

$('risk-cancel').onclick = () => {
 $('risk-dialog').close();
};

$('risk-accept').onclick = () => {
 risksAccepted = true;
 $('risk-dialog').close();
 controls();
};

async function beginMining() {
 if (!risksAccepted || running || busy || !online) return;

 busy = true;
 controls();
 try {
  await invoke('start_mining', {
   pool: $('pool').value,
   address: $('address').value,
   consent: risksAccepted
  });
  running = true;
 } catch(e) {
  alert(String(e));
 } finally {
  busy = false;
  controls();
 }
};

$('stop').onclick = async () => {
 busy = true;
 controls();
 try {
  await invoke('stop_mining');
  running = false;
 } catch(e) {
  alert(String(e));
 } finally {
  busy = false;
  controls();
 }
};

function temp(x) {
 return x == null ? 'Unavailable' : x.toFixed(1) + ' °C';
}

async function refresh() {
 try {
  const s = await invoke('snapshot');
  online = true;
  running = s.running;
  $('status').textContent = s.status || 'Ready';
  $('rate').textContent = s.hashrate.toFixed(2) + ' MH/s';
  $('accepted').textContent = s.accepted;
  $('rejected').textContent = s.rejected;
  $('gpu').textContent = temp(s.gpu_temp);
  $('cpu').textContent = temp(s.cpu_temp);
  $('elapsed').textContent = s.elapsed + ' s';
  const logs = s.logs.join('\n');
  if (logs && $('logs').textContent !== logs) {
   $('logs').textContent = logs;
   $('logs').scrollTop = $('logs').scrollHeight;
  }
 } catch(e) {
  online = false;
  $('status').textContent = 'Monitoring unavailable: ' + String(e);
 } finally {
  controls();
  setTimeout(refresh,750);
 }
}

controls();
refresh();

$('risk-dialog').addEventListener('cancel', () => {
 risksAccepted = false;
});

$('risk-dialog').showModal();
