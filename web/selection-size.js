// Only sizes cross the worker boundary. null means a directory.
self.onmessage = ({ data }) => {
  const bytes = data.reduce((sum, size) => sum + (size ?? 0), 0);
  const unit = Math.min(4, Math.floor(Math.log2(Math.max(bytes, 1)) / 10));
  const formatted =
    +(bytes / 1024 ** unit).toFixed(1) +
    " " +
    ["Б", "КБ", "МБ", "ГБ", "ТБ"][unit];
  self.postMessage(
    data.includes(null) ? "Без папок · " + formatted : formatted,
  );
};
