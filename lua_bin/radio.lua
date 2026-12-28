-- radio: servitor wznawiania radia po zerwaniu strumienia.
-- Wchodzi w zasięg przy `radio graj` (zamiar = atom `graj` w radio:ustawienia).
-- Gdy strumień z tej sesji skończy się (zerwanie, serwer zamknął), a zamiar
-- jest, PID 1 budzi go przez T; krok woła prymityw nośnika
-- karmazyn.radio.wznow(): nil = nic do zrobienia (albo jeszcze nie czas),
-- napis = radio gra znowu, błąd = próba nieudana (odstęp 4…60 s, do 10 prób,
-- zapisane w zamiarze). Udane wznowienie grzeje (praca), nieudane nie —
-- servitor stygnie i zasypia, PID 1 budzi go po odstępie. `radio stop`
-- odpina zamiar; `servitor down radio` wyłącza wznawianie.
local radio = karmazyn.radio
if not (radio and radio.wznow) then
  return nil
end
local ok, wynik = pcall(radio.wznow)
if not ok then
  print('wznowienie nieudane: ' .. tostring(wynik))
  return nil
end
if wynik then
  print(wynik)
  return true
end
return nil
