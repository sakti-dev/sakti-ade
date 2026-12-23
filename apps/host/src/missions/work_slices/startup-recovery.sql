UPDATE slice_generations SET state='interrupted',error_code='host_interrupted'
WHERE state='planning';
