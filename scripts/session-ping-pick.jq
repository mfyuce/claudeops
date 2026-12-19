# session-ping.sh hedef seçimi: ön eke uyan YEREL ve ÇALIŞAN oturumlar arasından EN YENİSİ.
# Sıra: addaki tarih sayısı, sonra `_N` soneki (sayısal: _10 > _2), sonra pid. (Eskiden ilk eşleşen alınıyordu: devir
# sırasında hem eski hem yeni oturum çalışırken istem eskisine düşüyordu.) Kullanım: jq -c --arg p ÖNEK -f bu-dosya
[.sessions[]
 | select(.running==true and (.host==null or .host=="" or .host=="local") and (.name|startswith($p)))
 | . + {_k: ((.name | capture("^[^0-9]*(?<d>[0-9]+)(_(?<n>[0-9]+))?") // {d:"0"})
           | [(.d|tonumber), ((.n // "0")|tonumber)])}]
| sort_by([._k[0], ._k[1], (.pid // 0)]) | last // empty | del(._k)
